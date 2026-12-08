#include "encode/dxf_plan.hpp"

#include <algorithm>
#include <cmath>
#include <map>
#include <set>
#include <unordered_map>

#include "cadcore/traverse.hpp"
#include "formats/dxf/document.hpp"
#include "formats/dxf/units.hpp"

namespace cadcore::enc::dxf_file {
namespace {

using formats::autocad::decompose_insert;
using formats::autocad::InsertPlacement;

constexpr const char* kModelSpace = "Model space";
constexpr std::string_view kPointsSuffix = " (points)";
constexpr int kMaxDepth = 128;   // the decoder stops at 128 nested blocks

bool ends_with(const std::string& s, std::string_view suffix) { return s.size() >= suffix.size() && s.compare(s.size() - suffix.size(), suffix.size(), suffix) == 0; }

// How a mesh is written: MESH entities, POINT entities (a point cloud, or a triangle mesh without triangles), or not at all.
enum class Kind : std::uint8_t { Triangles, Points, Empty };

Kind kind_of(const Mesh& m) {
    if (m.positions.empty()) return Kind::Empty;
    return m.topology == Topology::Triangles && !m.indices.empty() ? Kind::Triangles : Kind::Points;
}

// A node as the file will hold it: the block of that name, with its geometry and the nodes it places.
struct VNode {
    std::string name;
    Matrix4 transform = kIdentity;              // as written (identity when the source's has no INSERT)
    std::vector<std::uint32_t> meshes;          // written scene meshes, in order
    std::vector<std::uint32_t> lines;
    std::vector<std::uint32_t> kids;            // VNode indices
    std::uint32_t block = kNone;                // the block of this node, once built
    bool building = false;
};

class Planner {
public:
    Planner(const Scene& scene, Losses& losses)
        : scene_(scene), losses_(losses), kinds_(scene.meshes.size(), Kind::Empty), mesh_reached_(scene.meshes.size(), 0), line_reached_(scene.polylines.size(), 0),
          vnode_of_(scene.nodes.size(), kNone), mesh_names_(scene.meshes.size()) {
        for (std::size_t i = 0; i < kinds_.size(); ++i) kinds_[i] = kind_of(scene.meshes[i]);
    }

    Plan run() {
        Plan plan;
        plan.meshes.resize(scene_.meshes.size());
        plan.lines.resize(scene_.polylines.size());
        const auto insunits = formats::autocad::mm_to_insunits(scene_.unit_to_mm);
        plan.insunits = insunits ? *insunits : 4;
        if (!insunits) losses_.add("units", "coordinates are in units of " + std::to_string(scene_.unit_to_mm) + " mm; the drawing units ($INSUNITS) are the fixed list of the DXF Reference, millimetres are written");
        fold_root();
        const std::uint32_t root = build_root();
        blocks_.emplace_back();                      // the model space
        wrapper_edges_.assign(vnodes_.size(), 0);
        block_of(root, 0);
        for (unsigned e : wrapper_edges_) shared_wrappers_ += e > 1;
        name_blocks(plan);
        plan.blocks = std::move(blocks_);
        prepare(plan);
        report();
        return plan;
    }

private:
    // --- the source tree ----------------------------------------------------------------------------

    // The transform of the root cannot sit on the model space: it multiplies into its children (and its geometry moves to a node of its own).
    void fold_root() {
        eff_.resize(scene_.nodes.size());
        for (std::size_t i = 0; i < eff_.size(); ++i) eff_[i] = scene_.nodes[i].transform;
        if (scene_.nodes.empty() || scene_.nodes[0].transform == kIdentity) return;
        for (std::uint32_t c : scene_.nodes[0].children) eff_[c] = multiply(scene_.nodes[0].transform, eff_[c]);
    }

    std::string clean(const std::string& raw) {
        bool changed = false;
        std::string s = block_name(raw, changed);
        renamed_ += changed;
        return s;
    }

    // The matrix an INSERT can hold, else the identity.
    Matrix4 storable(const Matrix4& m) {
        InsertPlacement p;
        if (m == kIdentity || decompose_insert(m, p)) return m;
        ++bad_matrix_;
        return kIdentity;
    }

    // Point clouds carry the suffix the decoder adds to their block's name.
    void name_mesh(std::uint32_t mi) {
        std::string n = clean(scene_.meshes[mi].name);
        if (kinds_[mi] == Kind::Points && !ends_with(n, kPointsSuffix)) {
            n += kPointsSuffix;
            ++point_names_;
        }
        mesh_names_[mi] = std::move(n);
    }

    void take_geometry(const Node& src, VNode& v, std::vector<std::uint32_t>& meshes) {
        for (std::uint32_t mi : src.meshes) {
            if (!mesh_reached_[mi]) {
                mesh_reached_[mi] = 1;
                if (kinds_[mi] == Kind::Empty) {
                    ++empty_meshes_;
                } else {
                    name_mesh(mi);
                    if (kinds_[mi] == Kind::Points && scene_.meshes[mi].topology == Topology::Triangles) ++bare_;
                }
            }
            if (kinds_[mi] != Kind::Empty) meshes.push_back(mi);
        }
        for (std::uint32_t li : src.polylines) {
            line_reached_[li] = 1;
            if (scene_.polylines[li].points.size() >= 6) v.lines.push_back(li);
            else ++short_lines_;
        }
    }

    // Meshes that one block holds: at most a triangle mesh named like the block, then a point cloud named like the block + " (points)".
    bool inline_meshes(const VNode& v, const std::vector<std::uint32_t>& meshes) {
        if (meshes.size() > 2) return false;
        std::size_t at = 0;
        if (at < meshes.size() && kinds_[meshes[at]] == Kind::Triangles) {
            if (mesh_names_[meshes[at]] != v.name) return false;
            ++at;
        }
        if (at < meshes.size() && kinds_[meshes[at]] == Kind::Points) {
            if (mesh_names_[meshes[at]] != v.name + std::string(kPointsSuffix)) return false;
            ++at;
        }
        return at == meshes.size();
    }

    std::uint32_t add_vnode(VNode v) {
        vnodes_.push_back(std::move(v));
        return std::uint32_t(vnodes_.size() - 1);
    }

    // Meshes that do not fit their node's block get a node each, named like the mesh, before the node's own children.
    void place_meshes(std::uint32_t self, const std::vector<std::uint32_t>& meshes) {
        std::vector<std::uint32_t> kids;
        if (inline_meshes(vnodes_[self], meshes)) {
            vnodes_[self].meshes = meshes;
        } else {
            ++mesh_nodes_;
            for (std::uint32_t mi : meshes) {
                VNode k;
                k.name = mesh_names_[mi];
                if (kinds_[mi] == Kind::Points) k.name.resize(k.name.size() - kPointsSuffix.size());
                k.meshes = {mi};
                kids.push_back(add_vnode(std::move(k)));
            }
        }
        vnodes_[self].kids.insert(vnodes_[self].kids.begin(), kids.begin(), kids.end());
    }

    std::uint32_t build(std::uint32_t x, int depth) {
        if (vnode_of_[x] != kNone) return vnode_of_[x];
        if (depth > kMaxDepth) fail(EncodeErrorCode::Unsupported, "node tree nested deeper than " + std::to_string(kMaxDepth) + " blocks (the decoder's limit; a cycle?)");
        const Node& src = scene_.nodes[x];
        VNode v;
        v.name = clean(src.name);
        v.transform = storable(eff_[x]);
        std::vector<std::uint32_t> meshes;
        take_geometry(src, v, meshes);
        if (!src.properties.empty()) ++with_properties_;
        const std::uint32_t self = add_vnode(std::move(v));
        vnode_of_[x] = self;
        place_meshes(self, meshes);
        std::vector<std::uint32_t> kids;
        for (std::uint32_t c : src.children) kids.push_back(build(c, depth + 1));
        vnodes_[self].kids.insert(vnodes_[self].kids.end(), kids.begin(), kids.end());
        return self;
    }

    std::uint32_t build_root() {
        const bool has_nodes = !scene_.nodes.empty();
        Node virtual_root;
        if (!has_nodes) {
            for (std::uint32_t i = 0; i < scene_.meshes.size(); ++i) virtual_root.meshes.push_back(i);
            for (std::uint32_t i = 0; i < scene_.polylines.size(); ++i) virtual_root.polylines.push_back(i);
        }
        const Node& root = has_nodes ? scene_.nodes[0] : virtual_root;
        const bool moved = root.transform != kIdentity;
        if (!has_nodes || moved || root.name != kModelSpace)
            losses_.add("root-node", std::string("the root's name, transform and geometry have no place in a DXF: the model space is \"") + kModelSpace +
                                         "\", has no transform (it is applied to the root's children) and holds the root's geometry only when that transform is the identity");
        if (has_nodes && !root.properties.empty()) ++with_properties_;
        VNode v;
        v.name = kModelSpace;
        std::vector<std::uint32_t> meshes;
        VNode payload;                               // the root's own geometry as a node, when its transform keeps it from the model space
        if (moved) {
            payload.name = clean(root.name);
            payload.transform = storable(root.transform);
            take_geometry(root, payload, meshes);
        } else {
            take_geometry(root, v, meshes);
        }
        const std::uint32_t self = add_vnode(std::move(v));
        place_meshes(self, moved ? std::vector<std::uint32_t>{} : meshes);
        std::vector<std::uint32_t> kids;
        if (has_nodes)
            for (std::uint32_t c : root.children) kids.push_back(build(c, 1));
        vnodes_[self].kids.insert(vnodes_[self].kids.end(), kids.begin(), kids.end());
        if (moved && (!root.meshes.empty() || !root.polylines.empty())) {
            const std::uint32_t p = add_vnode(std::move(payload));
            place_meshes(p, meshes);
            vnodes_[self].kids.push_back(p);
        }
        return self;
    }

    // --- blocks --------------------------------------------------------------------------------------

    // A node that is only an INSERT of the block of its one child: no geometry, one child without transform and of the same name. The
    // decoder reads every INSERT as such a node (named like its block) over the node of the block.
    bool wrapper(const VNode& k) const {
        if (!k.meshes.empty() || !k.lines.empty() || k.kids.size() != 1) return false;
        const VNode& c = vnodes_[k.kids[0]];
        return c.transform == kIdentity && c.name == k.name;
    }

    static void put(std::string& key, const void* p, std::size_t n) { key.append(static_cast<const char*>(p), n); }
    template <class T> static void put(std::string& key, const T& v) { put(key, &v, sizeof v); }

    // The block of a node (nodes with equal content share it), its INSERTs with the transforms of their nodes.
    std::uint32_t block_of(std::uint32_t id, int depth) {
        if (vnodes_[id].block != kNone) return vnodes_[id].block;
        if (depth > kMaxDepth) fail(EncodeErrorCode::Unsupported, "node tree nested deeper than " + std::to_string(kMaxDepth) + " blocks (the decoder's limit; a cycle?)");
        Block b;
        const VNode& v = vnodes_[id];
        b.name = v.name;
        for (std::uint32_t mi : v.meshes) (kinds_[mi] == Kind::Triangles ? b.tri : b.pts) = mi;
        b.lines = v.lines;
        std::string key;
        put(key, std::uint32_t(v.name.size()));
        key += v.name;
        put(key, b.tri);
        put(key, b.pts);
        put(key, std::uint32_t(b.lines.size()));
        for (std::uint32_t li : b.lines) put(key, li);
        const std::vector<std::uint32_t> kids = v.kids;   // vnodes_ does not grow here, but the block may be reached again
        for (std::uint32_t k : kids) {
            const bool w = wrapper(vnodes_[k]);
            const std::uint32_t target = w ? vnodes_[k].kids[0] : k;
            Insert in;
            in.block = block_of(target, depth + 1);
            const Matrix4& t = vnodes_[k].transform;
            decompose_insert(t, in.place);
            if (w) ++wrapper_edges_[k];
            else ++blocked_;
            b.inserts.push_back(in);
            put(key, in.block);
            put(key, t);
        }
        // the model space (depth 0) is not shared
        if (depth == 0) {
            vnodes_[id].block = 0;
            blocks_[0] = std::move(b);
            return 0;
        }
        const auto it = interned_.find(key);
        if (it != interned_.end()) {
            if (owner_[it->second] != id) ++equal_blocks_;
            vnodes_[id].block = it->second;
            return it->second;
        }
        const std::uint32_t index = std::uint32_t(blocks_.size());
        blocks_.push_back(std::move(b));
        owner_.resize(blocks_.size());
        owner_[index] = id;
        interned_.emplace(std::move(key), index);
        vnodes_[id].block = index;
        return index;
    }

    // Names in order of first appearance, parents before what they insert; a name taken (ignoring case) by another block gets _2, _3, ...
    void name_blocks(Plan& plan) {
        std::set<std::string> used;
        std::vector<char> seen(blocks_.size(), 0);
        auto visit = [&](auto&& self, std::uint32_t id) -> void {
            if (seen[id]) return;
            seen[id] = 1;
            if (id != 0) {
                Block& b = blocks_[id];
                std::string name = b.name;
                for (unsigned k = 2; used.count(formats::autocad::upper_key(name)); ++k) name = b.name + "_" + std::to_string(k);
                used.insert(formats::autocad::upper_key(name));
                if (name != b.name) ++collisions_;
                b.name = name;
                plan.order.push_back(id);
            }
            for (const Insert& in : blocks_[id].inserts) self(self, in.block);
        };
        visit(visit, 0);
    }

    // --- data of the written meshes ------------------------------------------------------------------

    static std::size_t finite_copy(const std::vector<float>& src, const float*& pos, std::vector<float>& fixed) {
        std::size_t bad = 0;
        for (float f : src) bad += !std::isfinite(f);
        pos = src.data();
        if (bad) {
            fixed = src;
            for (float& f : fixed)
                if (!std::isfinite(f)) f = 0.0f;
            pos = fixed.data();
        }
        return bad;
    }

    void prepare(Plan& plan) {
        std::set<std::uint32_t> seen_meshes, seen_lines;
        std::size_t shared = 0;
        for (const Block& b : plan.blocks) {
            for (std::uint32_t mi : {b.tri, b.pts})
                if (mi != kNone && !seen_meshes.insert(mi).second) ++shared;
            for (std::uint32_t li : b.lines)
                if (!seen_lines.insert(li).second) ++shared;
        }
        shared_ = shared;
        for (std::uint32_t mi : seen_meshes) {
            const Mesh& m = scene_.meshes[mi];
            MeshData& d = plan.meshes[mi];
            non_finite_ += finite_copy(m.positions, d.pos, d.fixed);
            if (kinds_[mi] == Kind::Triangles) {
                bool varying;
                const std::vector<Color> per = triangle_colors(m, varying);
                for (std::uint32_t t = 0; t < per.size(); ++t) {
                    if (!d.runs.empty() && d.runs.back().color == per[t]) ++d.runs.back().count;
                    else d.runs.push_back({t, 1, per[t]});
                }
                tally_triangles(m, d);
            } else {
                tally_points(m);
            }
        }
        for (std::uint32_t li : seen_lines) {
            LineData& d = plan.lines[li];
            non_finite_ += finite_copy(scene_.polylines[li].points, d.pos, d.fixed);
        }
    }

    // What the decoder gives back of a triangle mesh: one colour run is the mesh's colour and has no groups; several runs are
    // the groups and the mesh's colour is the default.
    void tally_triangles(const Mesh& m, const MeshData& d) {
        normals_ += !m.normals.empty();
        vertex_colors_ += has_vertex_colors(m);
        kinds_differ_ += m.kind != BodyKind::Surface;
        bool differ;
        if (has_vertex_colors(m)) {   // the first corners' runs are the source's groups once the vertex colours are gone
            differ = d.runs.size() == 1 || !(m.color == kDefaultColor);
        } else if (d.runs.size() == 1) {
            differ = !m.groups.empty() || !(m.color == d.runs[0].color);
        } else {
            differ = !(m.color == kDefaultColor) || m.groups.size() != d.runs.size();
            for (std::size_t i = 0; !differ && i < d.runs.size(); ++i)
                differ = m.groups[i].first != d.runs[i].first || m.groups[i].count != d.runs[i].count || !(m.groups[i].color == d.runs[i].color);
        }
        groups_differ_ += differ;
    }

    // A point's colour is its entity's: the cloud's own colour is not stored, and a cloud without vertex colours gets them.
    void tally_points(const Mesh& m) {
        normals_ += !m.normals.empty();
        kinds_differ_ += m.kind != BodyKind::Unknown;
        point_colors_ += m.colors.empty() || !(m.color == kDefaultColor);
    }

    void report() {
        if (!scene_.warnings.empty()) losses_.add("warnings", std::to_string(scene_.warnings.size()) + " warnings of the scene are not stored; first: " + scene_.warnings.front());
        if (with_properties_) losses_.add("node-properties", std::to_string(with_properties_) + " nodes carry named properties, not stored");
        if (bad_matrix_) losses_.add("node-matrix", std::to_string(bad_matrix_) + " transforms are not a translation, rotation about an axis and scales along the block's axes (an INSERT); written as the identity");
        if (non_finite_) losses_.add("non-finite", std::to_string(non_finite_) + " NaN or infinite coordinates written as 0 (a DXF number is finite)");
        if (normals_) losses_.add("normals", std::to_string(normals_) + " meshes have normals; the entities have none");
        if (vertex_colors_) losses_.add("vertex-colors", std::to_string(vertex_colors_) + " meshes have vertex colours; a MESH has one colour, the first corner's colour of each triangle is written");
        if (groups_differ_) losses_.add("groups", std::to_string(groups_differ_) + " meshes have colour groups the decoder gives back in another form (equal neighbours merged, a single run as the mesh colour, overlaps resolved, the mesh colour of several runs not stored)");
        if (kinds_differ_) losses_.add("body-kind", std::to_string(kinds_differ_) + " meshes are marked solid or surface, not stored (the decoder reads triangles as surfaces)");
        if (point_colors_) losses_.add("point-colors", std::to_string(point_colors_) + " point clouds: the colour of a point is its entity's; the cloud's own colour is not stored and a cloud without vertex colours gets them");
        if (point_names_) losses_.add("point-mesh-names", std::to_string(point_names_) + " point clouds are named after their block + \" (points)\" by the decoder");
        if (bare_) losses_.add("topology", std::to_string(bare_) + " triangle meshes without triangles are written as points");
        if (empty_meshes_) losses_.add("empty-meshes", std::to_string(empty_meshes_) + " meshes without vertices are not written");
        if (short_lines_) losses_.add("polylines", std::to_string(short_lines_) + " polylines with fewer than two points are not written");
        report_unreferenced(losses_, std::size_t(std::count(mesh_reached_.begin(), mesh_reached_.end(), 0)), std::size_t(std::count(line_reached_.begin(), line_reached_.end(), 0)));
        if (renamed_) losses_.add("name-encoding", std::to_string(renamed_) + " names changed: control characters, characters forbidden in block names, bytes that are not UTF-8 and blanks at either end became '_', an empty name became \"unnamed\"");
        if (collisions_) losses_.add("name-collisions", std::to_string(collisions_) + " blocks share a name (ignoring case) with another of other content and got _2, _3, ...: the name of a node and of its mesh is its block's");
        if (mesh_nodes_) losses_.add("mesh-nodes", std::to_string(mesh_nodes_) + " nodes hold meshes other than one triangle mesh named like the node and one point cloud named like it + \" (points)\": each mesh got a node of its own");
        if (blocked_) losses_.add("node-blocks", std::to_string(blocked_) + " nodes are read back as an INSERT node over a block node (the decoder makes both of every INSERT)");
        if (equal_blocks_) losses_.add("equal-blocks", std::to_string(equal_blocks_) + " nodes with the same name, geometry and children are one block");
        if (shared_) losses_.add("mesh-instancing", std::to_string(shared_) + " meshes or polylines used by several blocks are read back as one copy per block");
        if (shared_wrappers_) losses_.add("shared-nodes", std::to_string(shared_wrappers_) + " nodes under several parents are read back once per parent (an INSERT is one node)");
    }

    const Scene& scene_;
    Losses& losses_;
    std::vector<Kind> kinds_;
    std::vector<char> mesh_reached_, line_reached_;
    std::vector<Matrix4> eff_;
    std::vector<VNode> vnodes_;
    std::vector<std::uint32_t> vnode_of_;
    std::vector<std::string> mesh_names_;        // of the written meshes: cleaned, point clouds with their suffix
    std::vector<unsigned> wrapper_edges_;        // by node: INSERTs that place it as a wrapper
    std::vector<Block> blocks_;
    std::vector<std::uint32_t> owner_{0};
    std::unordered_map<std::string, std::uint32_t> interned_;
    std::size_t renamed_ = 0, collisions_ = 0, point_names_ = 0, bad_matrix_ = 0, with_properties_ = 0, empty_meshes_ = 0, short_lines_ = 0, bare_ = 0, mesh_nodes_ = 0,
                blocked_ = 0, equal_blocks_ = 0, shared_ = 0, shared_wrappers_ = 0, non_finite_ = 0, normals_ = 0, vertex_colors_ = 0, groups_differ_ = 0, kinds_differ_ = 0,
                point_colors_ = 0;
};

}  // namespace

std::string block_name(const std::string& name, bool& changed) {
    static constexpr std::string_view forbidden = "<>/\\\":;?*|,=`";
    std::string out;
    for (std::size_t i = 0; i < name.size();) {
        unsigned cp;
        const std::size_t n = utf8_sequence(name, i, cp);
        const bool ok = n != 0 && cp >= 0x20 && !(n == 1 && forbidden.find(char(cp)) != std::string_view::npos);
        if (ok) { out.append(name, i, n); i += n; }
        else { out += '_'; ++i; }
    }
    for (std::size_t i = 0; i < out.size() && out[i] == ' '; ++i) out[i] = '_';
    for (std::size_t i = out.size(); i-- > 0 && out[i] == ' ';) out[i] = '_';
    if (out.empty()) out = "unnamed";
    changed = out != name;
    return out;
}

Plan make_plan(const Scene& scene, Losses& losses) {
    validate(scene);
    return Planner(scene, losses).run();
}

}  // namespace cadcore::enc::dxf_file
