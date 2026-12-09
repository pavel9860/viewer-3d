#include "encode/common.hpp"

#include <algorithm>
#include <cmath>

#include "cadcore/traverse.hpp"
#include "core/parallel.hpp"

namespace cadcore {

const char* to_string(EncodeErrorCode code) noexcept {
    switch (code) {
        case EncodeErrorCode::UnknownFormat: return "unknown-format";
        case EncodeErrorCode::UnknownVariant: return "unknown-variant";
        case EncodeErrorCode::InvalidScene: return "invalid-scene";
        case EncodeErrorCode::Unsupported: return "unsupported";
    }
    return "?";
}

EncodeError::EncodeError(EncodeErrorCode code, const std::string& message)
    : std::runtime_error(std::string(to_string(code)) + ": " + message), code_(code), message_(message) {}

}  // namespace cadcore

namespace cadcore::enc {

void fail(EncodeErrorCode code, const std::string& message) { throw EncodeError(code, message); }

void Losses::add(std::string feature, std::string detail) {
    for (const Loss& l : list_)
        if (l.feature == feature) return;
    list_.push_back({std::move(feature), std::move(detail)});
}

std::vector<TextBuf> format_ranges(std::size_t n, std::size_t bytes_per_item, unsigned threads,
                                   const std::function<void(std::size_t, std::size_t, TextBuf&)>& fn) {
    const std::size_t parts = n < 2 * kGrain ? 1 : thread_count(threads);
    std::vector<Slot<TextBuf>> out(parts);
    std::vector<std::function<void()>> tasks;
    for (std::size_t k = 0; k < parts; ++k)
        tasks.push_back([&, k] {
            const std::size_t b = n * k / parts, e = n * (k + 1) / parts;
            out[k].value = TextBuf((e - b) * bytes_per_item);
            fn(b, e, out[k].value);
        });
    run_all(tasks, threads);
    std::vector<TextBuf> pieces;
    for (auto& s : out) pieces.push_back(std::move(s.value));
    return pieces;
}

std::vector<std::uint8_t> Pieces::finish(unsigned threads) const {
    std::vector<std::size_t> at(list_.size() + 1, 0);
    for (std::size_t i = 0; i < list_.size(); ++i) at[i + 1] = at[i] + list_[i].size();
    std::vector<std::uint8_t> out(at.back());
    parallel_for(list_.size(), 1, at.back() < (1u << 20) ? 1 : threads, [&](std::size_t b, std::size_t e) {
        for (std::size_t i = b; i < e; ++i) std::memcpy(out.data() + at[i], list_[i].data(), list_[i].size());
    });
    return out;
}

bool has_vertex_colors(const Mesh& m) { return !m.colors.empty(); }

// --- validation -----------------------------------------------------------------------------------

void validate(const Scene& scene) {
    for (std::size_t i = 0; i < scene.meshes.size(); ++i) {
        const Mesh& m = scene.meshes[i];
        const std::string at = "mesh " + std::to_string(i) + ": ";
        if (m.positions.size() % 3) fail(EncodeErrorCode::InvalidScene, at + "positions is not a multiple of 3");
        const std::size_t nv = m.vertex_count();
        if (!m.normals.empty() && m.normals.size() != m.positions.size()) fail(EncodeErrorCode::InvalidScene, at + "normals do not parallel positions");
        if (!m.triangle_normals.empty()) {
            if (!m.normals.empty()) fail(EncodeErrorCode::InvalidScene, at + "both vertex and triangle normals");
            if (m.topology == Topology::Points) fail(EncodeErrorCode::InvalidScene, at + "point cloud with triangle normals");
            if (m.triangle_normals.size() != m.indices.size()) fail(EncodeErrorCode::InvalidScene, at + "triangle_normals is not 3 floats per triangle");
        }
        if (!m.colors.empty() && m.colors.size() != nv * 4) fail(EncodeErrorCode::InvalidScene, at + "colors is not 4 bytes per vertex");
        if (m.topology == Topology::Points) {
            if (!m.indices.empty()) fail(EncodeErrorCode::InvalidScene, at + "point cloud with indices");
            continue;
        }
        if (m.indices.size() % 3) fail(EncodeErrorCode::InvalidScene, at + "indices is not a multiple of 3");
        for (std::uint32_t v : m.indices)
            if (v >= nv) fail(EncodeErrorCode::InvalidScene, at + "index " + std::to_string(v) + " >= vertex count " + std::to_string(nv));
        const std::uint64_t tris = m.triangle_count();
        for (const FaceGroup& g : m.groups)
            if (std::uint64_t(g.first) + g.count > tris) fail(EncodeErrorCode::InvalidScene, at + "group leaves the triangle range");
    }
    for (std::size_t i = 0; i < scene.polylines.size(); ++i)
        if (scene.polylines[i].points.size() % 3) fail(EncodeErrorCode::InvalidScene, "polyline " + std::to_string(i) + ": points is not a multiple of 3");
    for (std::size_t i = 0; i < scene.nodes.size(); ++i) {
        const Node& n = scene.nodes[i];
        for (auto c : n.children)
            if (c >= scene.nodes.size()) fail(EncodeErrorCode::InvalidScene, "node " + std::to_string(i) + ": child index out of range");
        for (auto c : n.meshes)
            if (c >= scene.meshes.size()) fail(EncodeErrorCode::InvalidScene, "node " + std::to_string(i) + ": mesh index out of range");
        for (auto c : n.polylines)
            if (c >= scene.polylines.size()) fail(EncodeErrorCode::InvalidScene, "node " + std::to_string(i) + ": polyline index out of range");
    }
}

// --- flattening -----------------------------------------------------------------------------------

namespace {

void bake(const Matrix4& t, Part& p) {
    const Mesh& m = *p.mesh;
    p.identity = false;
    p.flip = mirrors(t);
    p.baked_positions.resize(m.positions.size());
    for (std::size_t i = 0; i + 2 < m.positions.size(); i += 3) {
        const auto r = apply(t, &m.positions[i]);
        for (int k = 0; k < 3; ++k) p.baked_positions[i + std::size_t(k)] = float(r[std::size_t(k)]);
    }
    const NormalMap map(t);
    auto normals = [&](const std::vector<float>& in, std::vector<float>& out) {
        out.resize(in.size());
        for (std::size_t i = 0; i + 2 < in.size(); i += 3) {
            const auto v = map(&in[i]);
            for (int r = 0; r < 3; ++r) out[i + std::size_t(r)] = v[std::size_t(r)];
        }
    };
    normals(m.normals, p.baked_normals);
    normals(m.triangle_normals, p.baked_triangle_normals);
}

// Per-vertex normals for a part with per-triangle normals, for formats that bind normals to vertices: a vertex takes
// the normal of the first triangle using it, and a vertex used by triangles of different normals is split (a copy per
// normal, appended after the part's vertices), so every corner keeps its normal. Unused vertices get 0 0 0.
struct VertexNormals {
    std::vector<float> normals;            // per vertex, the part's vertices then the copies
    std::vector<std::uint32_t> copy_of;    // the source vertex of each copy
    std::vector<std::uint32_t> indices;    // 3 per triangle, local to the part (corners in written order)
};

VertexNormals vertex_normals(const Part& p) {
    constexpr std::uint32_t kNone = 0xFFFFFFFFu;
    const Mesh& m = *p.mesh;
    const std::size_t nv = m.vertex_count();
    const std::vector<float>& tn = p.triangle_normals();
    VertexNormals out;
    out.normals.assign(nv * 3, 0.0f);
    out.indices.resize(m.indices.size());
    std::vector<std::uint32_t> next(nv, kNone);  // per vertex and copy: the next copy of the same source vertex
    std::vector<char> set(nv, 0);
    for (std::size_t t = 0; t < m.triangle_count(); ++t)
        for (std::size_t k = 0; k < 3; ++k) {
            const std::uint32_t v = p.index(t, k);
            const float* n = &tn[t * 3];
            std::uint32_t s = v;
            if (!set[v]) {
                set[v] = 1;
                std::memcpy(&out.normals[std::size_t(v) * 3], n, 12);
            } else {
                std::uint32_t last = v;
                while (s != kNone && std::memcmp(&out.normals[std::size_t(s) * 3], n, 12) != 0) last = s, s = next[s];
                if (s == kNone) {
                    s = std::uint32_t(nv + out.copy_of.size());
                    out.copy_of.push_back(v);
                    out.normals.insert(out.normals.end(), n, n + 3);
                    next.push_back(kNone);
                    next[last] = s;
                }
            }
            out.indices[t * 3 + k] = s;
        }
    return out;
}

}  // namespace

Parts collect(const Scene& scene, Losses& losses) {
    validate(scene);
    Parts out;
    std::vector<bool> mesh_used(scene.meshes.size(), false);
    std::size_t non_identity = 0, with_properties = 0;
    auto add_mesh = [&](std::uint32_t mi, const Matrix4& world) {
        mesh_used[mi] = true;
        Part p;
        p.mesh = &scene.meshes[mi];
        if (world != kIdentity) {
            bake(world, p);
            ++non_identity;
        }
        out.meshes.push_back(std::move(p));
    };
    auto add_line = [&](std::uint32_t li, const Matrix4& world) {
        const Polyline& pl = scene.polylines[li];
        Line l{pl.points, pl.color};
        if (world != kIdentity) {
            for (std::size_t i = 0; i + 2 < pl.points.size(); i += 3) {
                const auto r = apply(world, &pl.points[i]);
                for (int k = 0; k < 3; ++k) l.points[i + std::size_t(k)] = float(r[std::size_t(k)]);
            }
            ++non_identity;
        }
        out.lines.push_back(std::move(l));
    };
    std::vector<bool> line_seen(scene.polylines.size(), false);
    if (scene.nodes.empty()) {
        for (std::uint32_t i = 0; i < scene.meshes.size(); ++i) add_mesh(i, kIdentity);
        for (std::uint32_t i = 0; i < scene.polylines.size(); ++i) add_line(i, kIdentity);
    } else {
        auto visit = [&](auto&& self, std::uint32_t id, const Matrix4& parent, int depth) -> void {
            if (depth > 512) fail(EncodeErrorCode::InvalidScene, "node tree deeper than 512 (cycle?)");
            const Node& n = scene.nodes[id];
            const Matrix4 world = depth == 0 ? n.transform : multiply(parent, n.transform);
            if (!n.properties.empty()) ++with_properties;
            for (auto mi : n.meshes) add_mesh(mi, world);
            for (auto li : n.polylines) { add_line(li, world); line_seen[li] = true; }
            for (auto c : n.children) self(self, c, world, depth + 1);
        };
        visit(visit, 0, kIdentity, 0);
    }
    if (scene.nodes.size() > 1) {
        std::size_t instances = out.meshes.size() + out.lines.size();
        losses.add("node-tree", std::to_string(scene.nodes.size()) + " nodes flattened into one list of " + std::to_string(instances) +
                                    " objects (instances written once each; node names and hierarchy not stored)");
    }
    if (non_identity) losses.add("transforms", std::to_string(non_identity) + " node transforms applied to the coordinates");
    if (with_properties) losses.add("node-properties", std::to_string(with_properties) + " nodes carry named properties, not stored");
    const auto unused = std::count(mesh_used.begin(), mesh_used.end(), false);
    if (unused) losses.add("unreferenced-meshes", std::to_string(unused) + " meshes are not reachable from the root node and were not written");
    const auto lines_unused = std::count(line_seen.begin(), line_seen.end(), false);
    if (!scene.nodes.empty() && lines_unused)
        losses.add("unreferenced-polylines", std::to_string(lines_unused) + " polylines are not reachable from the root node and were not written");
    if (scene.unit_to_mm != 1.0) losses.add("units", "coordinates are in units of " + std::to_string(scene.unit_to_mm) + " mm; the format has no unit field");
    if (!scene.warnings.empty())
        losses.add("warnings", std::to_string(scene.warnings.size()) + " warnings of the scene (content its source could not give) are not stored; first: " + scene.warnings.front());
    std::size_t empty = 0;
    for (const Part& p : out.meshes) empty += p.mesh->positions.empty();
    if (empty) losses.add("empty-meshes", std::to_string(empty) + " meshes without vertices carry nothing a file could hold, not even their names");
    std::size_t kinds = 0;
    for (const Part& p : out.meshes) kinds += p.mesh->kind != BodyKind::Unknown;
    if (kinds) losses.add("body-kind", std::to_string(kinds) + " meshes are marked solid or surface, not stored");
    return out;
}

// --- colours --------------------------------------------------------------------------------------

std::vector<Run> colour_runs(const Mesh& m, bool& exact) {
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
    // Overlapping or unordered groups: later groups win, runs follow the triangles.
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

GroupLoss group_loss(const Mesh& m) {
    GroupLoss out;
    if (m.groups.empty()) return out;
    bool exact;
    const std::vector<Run> runs = colour_runs(m, exact);
    out.inexact = !exact;
    for (std::size_t r = 1; r < runs.size(); ++r) out.boundaries |= runs[r].color == runs[r - 1].color;
    return out;
}

std::vector<Color> triangle_colors(const Mesh& m, bool& varying) {
    const std::size_t tris = m.triangle_count();
    std::vector<Color> out(tris, m.color);
    varying = false;
    if (has_vertex_colors(m)) {
        auto at = [&](std::uint32_t v) { return Color{m.colors[v * 4], m.colors[v * 4 + 1], m.colors[v * 4 + 2], m.colors[v * 4 + 3]}; };
        for (std::size_t t = 0; t < tris; ++t) {
            out[t] = at(m.indices[t * 3]);
            varying |= !(at(m.indices[t * 3 + 1]) == out[t] && at(m.indices[t * 3 + 2]) == out[t]);
        }
        return out;
    }
    bool exact;
    for (const Run& r : colour_runs(m, exact))
        for (std::uint32_t t = r.first; t < r.first + r.count; ++t) out[t] = r.color;
    return out;
}

// --- merge ----------------------------------------------------------------------------------------

Merged merge(const Parts& parts, Losses& losses) {
    Merged out;
    std::size_t named = 0, point_parts = 0, triangle_parts = 0, with_normals = 0, with_colors = 0, face_colored = 0;
    for (const Part& p : parts.meshes) {
        const Mesh& m = *p.mesh;
        named += !m.name.empty();
        (m.topology == Topology::Points ? point_parts : triangle_parts) += 1;
        with_normals += m.has_normals();
        with_colors += has_vertex_colors(m);
        if (m.topology == Topology::Triangles && m.triangle_count() > 0 && (!m.groups.empty() || !(m.color == kDefaultColor))) ++face_colored;
    }
    if (parts.meshes.size() > 1) losses.add("mesh-boundaries", std::to_string(parts.meshes.size()) + " meshes merged into one vertex and face list");
    if (named) losses.add("mesh-names", std::to_string(named) + " mesh names not stored");
    if (point_parts && triangle_parts) losses.add("topology", "point clouds and triangle meshes share one vertex list; the points become unreferenced vertices");
    std::size_t bare = 0;
    for (const Part& p : parts.meshes) bare += p.mesh->topology == Topology::Triangles && p.mesh->indices.empty() && !p.mesh->positions.empty();
    if (bare) losses.add("topology", std::to_string(bare) + " meshes without triangles are read back as point clouds (or as unreferenced vertices of another mesh)");
    out.points_only = point_parts > 0 && triangle_parts == 0;
    if (with_normals && with_normals < parts.meshes.size()) losses.add("normals", "meshes without normals get 0 0 0 normals");
    if (with_colors && with_colors < parts.meshes.size()) losses.add("vertex-colors", "meshes without vertex colours get their mesh colour as vertex colours");
    const bool face_colors = face_colored > 0;
    bool groups_inexact = false, boundaries_lost = false;
    // Vertex splits first, so that every array is sized once.
    std::vector<VertexNormals> splits(parts.meshes.size());
    std::size_t vertices = 0, corners = 0;
    for (std::size_t i = 0; i < parts.meshes.size(); ++i) {
        const Mesh& m = *parts.meshes[i].mesh;
        if (!m.triangle_normals.empty()) splits[i] = vertex_normals(parts.meshes[i]);
        vertices += m.vertex_count() + splits[i].copy_of.size();
        corners += m.topology == Topology::Triangles ? m.indices.size() : 0;
    }
    out.xyz.reserve(vertices * 3);
    if (with_normals) out.normals.reserve(vertices * 3);
    if (with_colors) out.rgba.reserve(vertices * 4);
    out.indices.resize(corners);
    if (face_colors) out.face_colors.reserve(corners / 3);
    std::uint32_t* idx = out.indices.data();
    for (std::size_t i = 0; i < parts.meshes.size(); ++i) {
        const Part& p = parts.meshes[i];
        const Mesh& m = *p.mesh;
        const VertexNormals& split = splits[i];
        const std::uint32_t base = std::uint32_t(out.xyz.size() / 3);
        const std::size_t nv = m.vertex_count();
        out.xyz.insert(out.xyz.end(), p.positions().begin(), p.positions().end());
        for (std::uint32_t v : split.copy_of) out.xyz.insert(out.xyz.end(), &p.positions()[std::size_t(v) * 3], &p.positions()[std::size_t(v) * 3] + 3);
        if (with_normals) {
            if (!m.triangle_normals.empty()) out.normals.insert(out.normals.end(), split.normals.begin(), split.normals.end());
            else if (m.normals.empty()) out.normals.insert(out.normals.end(), nv * 3, 0.0f);
            else out.normals.insert(out.normals.end(), p.normals().begin(), p.normals().end());
        }
        if (with_colors) {
            if (has_vertex_colors(m)) {
                out.rgba.insert(out.rgba.end(), m.colors.begin(), m.colors.end());
                for (std::uint32_t v : split.copy_of) out.rgba.insert(out.rgba.end(), &m.colors[std::size_t(v) * 4], &m.colors[std::size_t(v) * 4] + 4);
            } else {
                for (std::size_t k = 0; k < nv + split.copy_of.size(); ++k) out.rgba.insert(out.rgba.end(), {m.color.r, m.color.g, m.color.b, m.color.a});
            }
        }
        if (m.topology == Topology::Triangles) {
            if (!m.triangle_normals.empty())
                for (std::uint32_t v : split.indices) *idx++ = base + v;
            else
                for (std::size_t t = 0; t < m.triangle_count(); ++t)
                    for (std::size_t k = 0; k < 3; ++k) *idx++ = base + p.index(t, k);
            if (face_colors) {
                bool exact;
                const GroupLoss gl = group_loss(m);
                groups_inexact |= gl.inexact;
                boundaries_lost |= gl.boundaries;
                for (const Run& run : colour_runs(m, exact)) out.face_colors.insert(out.face_colors.end(), run.count, run.color);
            }
        }
    }
    if (groups_inexact) losses.add("groups", "overlapping or unordered face groups resolved to one colour per triangle");
    if (boundaries_lost) losses.add("group-boundaries", "adjacent face groups of equal colour are stored as one run of faces");
    out.lines = parts.lines;
    return out;
}

}  // namespace cadcore::enc
