// The web viewer's display file (KINS v2, see kins2.hpp) with the instance tree (see viewmesh.hpp).
#include "cadcore/viewmesh.hpp"

#include "cadcore/kins2.hpp"

#include <algorithm>
#include <cmath>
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

// The feature tree of a part as the node's optional "features" field (layout in kernel/KINS2.md).
static void features_json(std::string& o, const PartFeatures& pf) {
    auto ints = [&](const std::vector<std::int32_t>& v) {
        o += '[';
        for (std::size_t k = 0; k < v.size(); ++k) { if (k) o += ','; o += std::to_string(v[k]); }
        o += ']';
    };
    o += "\"features\":{\"container\":"; json_str(o, pf.container);
    o += ",\"release\":"; json_str(o, pf.release);
    o += std::string(",\"complete\":") + (pf.complete ? "true" : "false") + ",\"list\":[";
    for (std::size_t i = 0; i < pf.features.size(); ++i) {
        const Feature& f = pf.features[i];
        if (i) o += ',';
        o += "{\"id\":" + std::to_string(f.id) + ",\"kind\":" + std::to_string(f.kind) + ",\"type\":"; json_str(o, f.type);
        o += ",\"name\":"; json_str(o, f.name);
        o += ",\"parent\":" + std::to_string(f.parent) + ",\"kids\":"; ints(f.children);
        o += ",\"params\":[";
        for (std::size_t k = 0; k < f.params.size(); ++k) {
            const FeatureParam& p = f.params[k];
            if (k) o += ',';
            o += '['; json_str(o, p.name); o += ','; json_str(o, p.type); o += ','; json_str(o, p.value); o += ','; json_str(o, p.unit); o += ']';
        }
        o += "],\"links\":[";
        for (std::size_t k = 0; k < f.links.size(); ++k) {
            const FeatureLink& l = f.links[k];
            if (k) o += ',';
            o += '['; json_str(o, l.attr); o += ','; ints(l.to); o += ','; json_str(o, l.other); o += ']';
        }
        o += "]}";
    }
    o += "]}";
}

// The baked triangles, the tree and the instance table of a scene. With `split`, a part waiting for its exact B-rep meshing
// (Scene::brep_parts with an IR) gets an instance of its own whose ranges are tokens (see ViewParts) instead of triangles, and its
// loss warning is left to the merge.
static ViewParts assemble(Scene s, bool split) {
    ViewParts vp;
    // File normals are carried into the display file when any triangle mesh has them; a mesh without (and a corner whose normal is
    // zero or not finite) gets the normal of its triangle, which is what the page draws for a mesh without normals.
    bool with_normals = false;
    for (const Mesh& m : s.meshes) with_normals = with_normals || (m.topology == Topology::Triangles && m.has_normals() && m.triangle_count() > 0);
    std::vector<float>& nrm = vp.nrm;
    std::vector<float>& pos = vp.pos;
    std::vector<std::uint32_t>& tri = vp.tri;
    std::vector<std::uint32_t>& face = vp.face;
    std::string inst = "[", nodes;
    std::uint32_t next_face = 0, n_inst = 0;
    if (s.nodes.empty()) s.make_flat_root("root");
    // the nodes that wait for a B-rep
    std::vector<std::vector<std::size_t>> waiting(s.nodes.size());
    std::vector<std::string> kept_warnings;
    if (split) {
        std::vector<std::string> drop;
        for (std::size_t i = 0; i < s.brep_parts.size(); ++i) {
            if (s.brep_parts[i].ir.empty()) continue;
            waiting.at(s.brep_parts[i].node == kNoNode ? 0 : s.brep_parts[i].node).push_back(i);
            drop.push_back(s.brep_parts[i].warning);
        }
        for (const auto& w : s.warnings) {
            const auto d = std::find(drop.begin(), drop.end(), w);
            if (d != drop.end()) drop.erase(d); else kept_warnings.push_back(w);
        }
    } else kept_warnings = s.warnings;
    auto bake = [&](const Node& n, const Matrix4& world, std::uint32_t node_index) -> int {
        std::uint32_t t0 = std::uint32_t(tri.size() / 3), f0 = next_face;
        const bool flip = mirrors(world);
        for (auto mi : n.meshes) {
            const Mesh& m = s.meshes.at(mi);
            if (m.topology != Topology::Triangles) continue;
            const std::uint32_t v0 = std::uint32_t(pos.size() / 3);
            const NormalMap nmap(world);
            const bool own = with_normals && m.has_normals();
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
                const std::size_t c1 = flip ? 2 : 1, c2 = flip ? 1 : 2;
                tri.insert(tri.end(), {v0 + ix[0], v0 + ix[c1], v0 + ix[c2]});
                if (with_normals) {
                    const std::size_t corner[3] = {0, c1, c2};
                    float flat[3] = {0, 0, 0};
                    bool have_flat = false;
                    for (const std::size_t c : corner) {
                        std::array<float, 3> n = {0, 0, 0};
                        bool ok = false;
                        if (own) {
                            n = nmap(m.corner_normal(t, c));
                            ok = std::isfinite(n[0]) && std::isfinite(n[1]) && std::isfinite(n[2]) && (n[0] != 0 || n[1] != 0 || n[2] != 0);
                        }
                        if (!ok) {
                            if (!have_flat) {  // the triangle's normal in the output winding
                                const float* a = &pos[std::size_t(v0 + ix[0]) * 3];
                                const float* b = &pos[std::size_t(v0 + ix[c1]) * 3];
                                const float* d = &pos[std::size_t(v0 + ix[c2]) * 3];
                                const double ux = double(b[0]) - a[0], uy = double(b[1]) - a[1], uz = double(b[2]) - a[2];
                                const double vx = double(d[0]) - a[0], vy = double(d[1]) - a[1], vz = double(d[2]) - a[2];
                                double x = uy * vz - uz * vy, y = uz * vx - ux * vz, z = ux * vy - uy * vx;
                                const double len = std::sqrt(x * x + y * y + z * z);
                                if (len > 0) { x /= len; y /= len; z /= len; }
                                flat[0] = float(x); flat[1] = float(y); flat[2] = float(z);
                                have_flat = true;
                            }
                            n = {flat[0], flat[1], flat[2]};
                        }
                        nrm.insert(nrm.end(), n.begin(), n.end());
                    }
                }
                face.push_back(f0 + gid[t]);
            }
            next_face += ng;
        }
        const std::uint32_t nt = std::uint32_t(tri.size() / 3) - t0;
        // B-rep parts of this node: an instance each, the ranges filled in by the merge
        int brep_id = -1;
        for (std::size_t bi : waiting.at(node_index)) {
            const std::size_t k = vp.breps.size();
            if (n_inst) inst += ',';
            inst += "{\"name\":"; json_str(inst, n.name);
            inst += ",\"tri\":[@T" + std::to_string(k) + "@,@N" + std::to_string(k) + "@],\"face\":[@F" + std::to_string(k) + "@,@M" + std::to_string(k) + "@]}";
            vp.breps.push_back({bi, world, s.brep_parts[bi].warning});
            if (brep_id < 0) brep_id = int(n_inst);
            ++n_inst;
        }
        if (nt == 0) return brep_id;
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
        const int id = bake(n, world, ni);
        out += "{\"name\":"; json_str(out, n.name);
        out += ",\"inst\":" + std::to_string(id);
        if (!n.properties.empty()) {
            out += ",\"props\":[";
            for (std::size_t k = 0; k < n.properties.size(); ++k) { if (k) out += ','; out += '['; json_str(out, n.properties[k].first); out += ','; json_str(out, n.properties[k].second); out += ']'; }
            out += ']';
        }
        for (const PartFeatures& pf : s.part_features)
            if ((pf.node == kNoNode ? 0u : pf.node) == ni) { out += ','; features_json(out, pf); break; }
        out += ",\"kids\":[";
        for (std::size_t k = 0; k < n.children.size(); ++k) { if (k) out += ','; walk(n.children[k], world, out, depth + 1); }
        out += "]}";
    };
    walk(0, kIdentity, nodes, 0);
    inst += ']';
    std::string tree = "{\"format\":"; json_str(tree, s.format);
    tree += ",\"unit_to_mm\":" + std::to_string(s.unit_to_mm) + ",\"warnings\":[";
    for (std::size_t i = 0; i < kept_warnings.size(); ++i) { if (i) tree += ','; json_str(tree, kept_warnings[i]); }
    if (split && !vp.breps.empty()) tree += kept_warnings.empty() ? "@WARN0@" : "@WARN@";
    tree += "],\"nodes\":" + nodes + ",\"instances\":" + inst + "}";
    vp.tree = std::move(tree);
    vp.instances = n_inst;
    vp.warnings = kept_warnings.size();
    vp.faces = 0;
    for (std::uint32_t f : face) vp.faces = std::max(vp.faces, f + 1);
    return vp;
}

ViewParts view_parts(Scene scene) { return assemble(std::move(scene), true); }

ViewMesh view_mesh(Scene scene) {
    ViewParts p = assemble(std::move(scene), false);
    ViewMesh r;
    KinsPart part;
    part.pos = std::move(p.pos); part.tri = std::move(p.tri); part.face = std::move(p.face); part.nrm = std::move(p.nrm);
    r.triangles = part.tri.size() / 3; r.instances = p.instances; r.warnings = p.warnings;
    r.bytes = kins2_bytes(part, p.tree, p.faces);
    return r;
}

}  // namespace cadcore
