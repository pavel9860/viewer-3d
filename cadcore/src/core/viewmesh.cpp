// The web viewer's mesh file with the instance tree (see viewmesh.hpp).
#include "cadcore/viewmesh.hpp"

#include <cstdio>
#include <functional>
#include <stdexcept>

#include "cadcore/traverse.hpp"

namespace cadcore {

static void json_str(std::string& o, const std::string& s) {
    o += '"';
    for (unsigned char c : s) {
        if (c == '"' || c == '\\') { o += '\\'; o += char(c); }
        else if (c < 0x20) { char b[8]; std::snprintf(b, sizeof b, "\\u%04x", c); o += b; }
        else o += char(c);
    }
    o += '"';
}

ViewMesh view_mesh(Scene s) {
    std::vector<float> pos;
    std::vector<std::uint32_t> tri, face;
    std::string inst = "[", nodes;
    std::uint32_t next_face = 0, n_inst = 0;
    auto bake = [&](const Node& n, const Matrix4& world) -> int {
        std::uint32_t t0 = std::uint32_t(tri.size() / 3), f0 = next_face;
        const bool flip = mirrors(world);
        for (auto mi : n.meshes) {
            const Mesh& m = s.meshes.at(mi);
            if (m.topology != Topology::Triangles) continue;
            const std::uint32_t v0 = std::uint32_t(pos.size() / 3);
            for (std::size_t v = 0; v < m.vertex_count(); ++v) {
                const auto w = apply(world, &m.positions[v * 3]);
                pos.insert(pos.end(), {float(w[0]), float(w[1]), float(w[2])});
            }
            // one id per source face group; triangles outside any group share the mesh's id
            std::vector<std::uint32_t> gid(m.triangle_count(), 0);
            std::uint32_t ng = 1;
            for (const auto& g : m.groups) { for (std::uint32_t t = g.first; t < g.first + g.count && t < gid.size(); ++t) gid[t] = ng; ++ng; }
            for (std::size_t t = 0; t < m.triangle_count(); ++t) {
                const std::uint32_t* ix = &m.indices[t * 3];
                tri.insert(tri.end(), {v0 + ix[0], v0 + ix[flip ? 2 : 1], v0 + ix[flip ? 1 : 2]});
                face.push_back(f0 + gid[t]);
            }
            next_face += ng;
        }
        const std::uint32_t nt = std::uint32_t(tri.size() / 3) - t0;
        if (nt == 0) return -1;
        if (n_inst) inst += ',';
        inst += "{\"name\":"; json_str(inst, n.name);
        inst += ",\"tri\":[" + std::to_string(t0) + "," + std::to_string(nt) + "],\"face\":[" + std::to_string(f0) + "," + std::to_string(next_face - f0) + "]}";
        return int(n_inst++);
    };
    // the tree with the world transforms composed on the way down
    std::function<void(std::uint32_t, const Matrix4&, std::string&, int)> walk = [&](std::uint32_t ni, const Matrix4& parent, std::string& out, int depth) {
        if (depth > 512) throw std::runtime_error("scene tree deeper than 512");
        const Node& n = s.nodes.at(ni);
        const Matrix4 world = multiply(parent, n.transform);
        const int id = bake(n, world);
        out += "{\"name\":"; json_str(out, n.name);
        out += ",\"inst\":" + std::to_string(id);
        if (!n.properties.empty()) {
            out += ",\"props\":[";
            for (std::size_t k = 0; k < n.properties.size(); ++k) { if (k) out += ','; out += '['; json_str(out, n.properties[k].first); out += ','; json_str(out, n.properties[k].second); out += ']'; }
            out += ']';
        }
        out += ",\"kids\":[";
        for (std::size_t k = 0; k < n.children.size(); ++k) { if (k) out += ','; walk(n.children[k], world, out, depth + 1); }
        out += "]}";
    };
    if (s.nodes.empty()) s.make_flat_root("root");
    walk(0, kIdentity, nodes, 0);
    inst += ']';
    std::string tree = "{\"format\":"; json_str(tree, s.format);
    tree += ",\"unit_to_mm\":" + std::to_string(s.unit_to_mm) + ",\"warnings\":[";
    for (std::size_t i = 0; i < s.warnings.size(); ++i) { if (i) tree += ','; json_str(tree, s.warnings[i]); }
    tree += "],\"nodes\":" + nodes + ",\"instances\":" + inst + "}";
    ViewMesh r;
    auto u32 = [&](std::uint32_t v) { const auto* p = reinterpret_cast<const std::uint8_t*>(&v); r.bytes.insert(r.bytes.end(), p, p + 4); };
    auto raw = [&](const void* p, std::size_t n) { const auto* q = static_cast<const std::uint8_t*>(p); r.bytes.insert(r.bytes.end(), q, q + n); };
    u32(std::uint32_t(pos.size() / 3)); u32(std::uint32_t(tri.size() / 3));
    raw(pos.data(), pos.size() * 4); raw(tri.data(), tri.size() * 4); raw(face.data(), face.size() * 4);
    raw("TREE", 4); u32(std::uint32_t(tree.size())); raw(tree.data(), tree.size());
    r.triangles = tri.size() / 3; r.instances = n_inst; r.warnings = s.warnings.size();
    return r;
}

}  // namespace cadcore
