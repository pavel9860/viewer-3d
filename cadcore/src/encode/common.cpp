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

void report_unreferenced(Losses& losses, std::size_t meshes, std::size_t polylines) {
    if (meshes) losses.add("unreferenced-meshes", std::to_string(meshes) + " meshes are not reachable from the root node and were not written");
    if (polylines) losses.add("unreferenced-polylines", std::to_string(polylines) + " polylines are not reachable from the root node and were not written");
}

std::size_t utf8_sequence(const std::string& s, std::size_t i, unsigned& cp) {
    const unsigned char c = static_cast<unsigned char>(s[i]);
    if (c < 0x80) { cp = c; return 1; }
    const std::size_t n = c >= 0xF0 && c <= 0xF4 ? 4 : c >= 0xE0 && c < 0xF0 ? 3 : c >= 0xC2 && c < 0xE0 ? 2 : 0;
    if (n == 0 || i + n > s.size()) return 0;
    cp = c & (0xFFu >> (n + 1));
    for (std::size_t k = 1; k < n; ++k) {
        const unsigned char t = static_cast<unsigned char>(s[i + k]);
        if ((t & 0xC0) != 0x80) return 0;
        cp = cp << 6 | (t & 63u);
    }
    if ((n == 3 && (cp < 0x800 || (cp >= 0xD800 && cp <= 0xDFFF))) || (n == 4 && (cp < 0x10000 || cp > 0x10FFFF))) return 0;
    return n;
}

std::string xml_chars(const std::string& s, bool& bad) {
    std::string out;
    out.reserve(s.size());
    for (std::size_t i = 0; i < s.size();) {
        const unsigned char c = static_cast<unsigned char>(s[i]);
        if (c < 0x80) {
            if (c < 0x20 && c != '\t' && c != '\n' && c != '\r') { out += "\xEF\xBF\xBD"; bad = true; }
            else out += char(c);
            ++i;
            continue;
        }
        unsigned cp;
        const std::size_t n = utf8_sequence(s, i, cp);
        if (n != 0 && cp != 0xFFFE && cp != 0xFFFF) { out.append(s, i, n); i += n; }
        else { out += "\xEF\xBF\xBD"; bad = true; ++i; }
    }
    return out;
}

bool put_xml_attr(std::string& out, const std::string& s) {
    bool bad = false;
    for (char c : xml_chars(s, bad)) {
        if (c == '&') out += "&amp;";
        else if (c == '<') out += "&lt;";
        else if (c == '>') out += "&gt;";
        else if (c == '"') out += "&quot;";
        else if (c == '\t') out += "&#9;";
        else if (c == '\n') out += "&#10;";
        else if (c == '\r') out += "&#13;";
        else out += c;
    }
    return bad;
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

Bytes Pieces::finish(unsigned threads) {
    std::vector<std::size_t> at(list_.size() + 1, 0);
    for (std::size_t i = 0; i < list_.size(); ++i) at[i + 1] = at[i] + list_[i].size();
    Bytes out(at.back());
    parallel_for(list_.size(), 1, at.back() < (1u << 20) ? 1 : threads, [&](std::size_t b, std::size_t e) {
        for (std::size_t i = b; i < e; ++i) std::memcpy(out.data() + at[i], list_[i].data(), list_[i].size());
        for (std::size_t i = b; i < e; ++i) list_[i].release();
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
    std::vector<float> normals;            // per vertex of the part
    std::vector<float> copy_normals;       // 3 per copy
    std::vector<std::uint32_t> copy_of;    // the source vertex of each copy
};

// The corner indices, local to the part and in written order, go to ix (3 per triangle).
VertexNormals vertex_normals(const Part& p, std::uint32_t* const ix) {
    constexpr std::uint32_t kNone = 0xFFFFFFFFu, kUnset = 0xFFFFFFFEu;
    const Mesh& m = *p.mesh;
    const std::size_t nv = m.vertex_count(), tris = m.triangle_count();
    const float* tn = p.triangle_normals().data();
    VertexNormals out;
    out.normals.assign(nv * 3, 0.0f);
    // Per vertex: kUnset until a triangle uses it, then the first copy of it (kNone when there is none); the copies
    // chain through next_copy.
    std::vector<std::uint32_t> next(nv, kUnset), next_copy;
    float* const vn = out.normals.data();
    const std::uint32_t* const src = m.indices.data();
    const std::size_t c1 = p.flip ? 2 : 1, c2 = p.flip ? 1 : 2;
    for (std::size_t t = 0; t < tris; ++t) {
        const float* n = tn + t * 3;
        const std::uint32_t corner[3] = {src[t * 3], src[t * 3 + c1], src[t * 3 + c2]};
        for (std::size_t k = 0; k < 3; ++k) {
            const std::uint32_t v = corner[k];
            std::uint32_t s = v;
            if (next[v] == kUnset) {
                next[v] = kNone;
                std::memcpy(vn + std::size_t(v) * 3, n, 12);
            } else if (std::memcmp(vn + std::size_t(v) * 3, n, 12) != 0) {
                std::uint32_t* link = &next[v];
                for (;;) {
                    if (*link == kNone) {
                        s = std::uint32_t(nv + out.copy_of.size());
                        *link = s;
                        out.copy_of.push_back(v);
                        out.copy_normals.insert(out.copy_normals.end(), n, n + 3);
                        next_copy.push_back(kNone);
                        break;
                    }
                    s = *link;
                    if (std::memcmp(&out.copy_normals[(std::size_t(s) - nv) * 3], n, 12) == 0) break;
                    link = &next_copy[std::size_t(s) - nv];
                }
            }
            ix[t * 3 + k] = s;
        }
    }
    return out;
}

}  // namespace

VertexNormalScene::VertexNormalScene(const Scene& source) : source_(&source) {
    bool any = false;
    for (const Mesh& m : source.meshes) any |= !m.triangle_normals.empty();
    if (!any) return;
    validate(source);
    own_ = std::make_unique<Scene>(source);
    for (Mesh& m : own_->meshes) {
        if (m.triangle_normals.empty()) continue;
        Part p;
        p.mesh = &m;
        std::vector<std::uint32_t> ix(m.indices.size());
        VertexNormals split = vertex_normals(p, ix.data());
        for (std::uint32_t v : split.copy_of) {
            m.positions.insert(m.positions.end(), m.positions.begin() + std::ptrdiff_t(v) * 3, m.positions.begin() + std::ptrdiff_t(v) * 3 + 3);
            if (!m.colors.empty()) m.colors.insert(m.colors.end(), m.colors.begin() + std::ptrdiff_t(v) * 4, m.colors.begin() + std::ptrdiff_t(v) * 4 + 4);
        }
        m.normals = std::move(split.normals);
        m.normals.insert(m.normals.end(), split.copy_normals.begin(), split.copy_normals.end());
        m.triangle_normals.clear();
        m.triangle_normals.shrink_to_fit();
        m.indices = std::move(ix);
    }
}

Parts collect(const Scene& scene, Losses& losses, bool kinds_stored) {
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
    if (kinds && !kinds_stored) losses.add("body-kind", std::to_string(kinds) + " meshes are marked solid or surface, not stored");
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

Merged merge(const Parts& parts, Losses& losses, unsigned threads) {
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
    const std::size_t np = parts.meshes.size();
    std::vector<std::size_t> vbase(np + 1, 0), cbase(np + 1, 0);  // first vertex and first corner of each part
    for (std::size_t i = 0; i < np; ++i) {
        const Mesh& m = *parts.meshes[i].mesh;
        cbase[i + 1] = cbase[i] + (m.topology == Topology::Triangles ? m.indices.size() : 0);
    }
    const std::size_t corners = cbase[np];
    // Waking the workers for a batch costs about 0.4 ms of CPU time (measured), so the merge runs on the calling thread
    // unless it holds several milliseconds of work: about 3.5 ns per vertex or triangle.
    std::size_t items = corners / 3;
    for (const Part& p : parts.meshes) items += p.mesh->vertex_count();
    constexpr double kNsPerItem = 3.5, kParallelMinNs = 4e6;
    if (double(items) * kNsPerItem < kParallelMinNs) threads = 1;
    // One part whose arrays are used as they are needs no copy: the merged arrays refer to the part's.
    const bool whole = np == 1 && parts.meshes[0].mesh->triangle_normals.empty();
    const Part* const p0 = np ? &parts.meshes[0] : nullptr;
    const bool view_xyz = whole;
    const bool view_normals = whole && with_normals && !p0->mesh->normals.empty();
    const bool view_rgba = whole && with_colors && has_vertex_colors(*p0->mesh);
    const bool view_indices = whole && p0->mesh->topology == Topology::Triangles && !p0->flip;
    std::uint32_t* index_dst = nullptr;
    if (view_indices) out.indices.view(p0->mesh->indices.data(), corners);
    else index_dst = (out.indices.edit().resize(corners), out.indices.edit().data());
    // Vertex splits first (parts are independent; the corners of a split part are written part-local), so that every
    // other array is sized once.
    std::vector<VertexNormals> splits(np);
    {
        std::vector<std::size_t> todo;
        for (std::size_t i = 0; i < np; ++i)
            if (!parts.meshes[i].mesh->triangle_normals.empty()) todo.push_back(i);
        parallel_for(todo.size(), 1, threads, [&](std::size_t b, std::size_t e) {
            for (std::size_t k = b; k < e; ++k) splits[todo[k]] = vertex_normals(parts.meshes[todo[k]], index_dst + cbase[todo[k]]);
        });
    }
    for (std::size_t i = 0; i < np; ++i) vbase[i + 1] = vbase[i] + parts.meshes[i].mesh->vertex_count() + splits[i].copy_of.size();
    const std::size_t vertices = vbase[np];
    float* xyz_dst = nullptr;
    float* normals_dst = nullptr;
    std::uint8_t* rgba_dst = nullptr;
    if (view_xyz) out.xyz.view(p0->positions().data(), p0->positions().size());
    else xyz_dst = (out.xyz.edit().resize(vertices * 3), out.xyz.edit().data());
    if (view_normals) out.normals.view(p0->normals().data(), p0->normals().size());
    else if (with_normals) normals_dst = (out.normals.edit().resize(vertices * 3), out.normals.edit().data());
    if (view_rgba) out.rgba.view(p0->mesh->colors.data(), p0->mesh->colors.size());
    else if (with_colors) rgba_dst = (out.rgba.edit().resize(vertices * 4), out.rgba.edit().data());
    if (face_colors) out.face_colors.resize(corners / 3);
    std::vector<char> inexact(np, 0), boundaries(np, 0);

    // One task per piece of a part's arrays: whole parts when small, ranges of vertices or triangles when large.
    constexpr std::size_t kPiece = 1u << 17;
    std::vector<std::function<void()>> tasks;
    for (std::size_t i = 0; i < np; ++i) {
        const Part& p = parts.meshes[i];
        const Mesh& m = *p.mesh;
        const VertexNormals& split = splits[i];
        const std::size_t nv = m.vertex_count(), nc = split.copy_of.size();
        const bool tris = m.topology == Topology::Triangles;
        const std::uint32_t base = std::uint32_t(vbase[i]);
        const std::size_t ntri = tris ? m.triangle_count() : 0;
        // vertices [b, e) of the part (copies are vertices nv + k): positions, normals, colours
        auto vertex_task = [&, i, nv](std::size_t b, std::size_t e) {
            const float* pos = p.positions().data();
            const std::size_t be = std::min(e, nv);
            if (xyz_dst) {
                float* xyz = xyz_dst + vbase[i] * 3;
                if (b < be) std::memcpy(xyz + b * 3, pos + b * 3, (be - b) * 12);
                for (std::size_t k = std::max(b, nv); k < e; ++k) std::memcpy(xyz + k * 3, pos + std::size_t(split.copy_of[k - nv]) * 3, 12);
            }
            if (normals_dst) {
                float* dst = normals_dst + vbase[i] * 3;
                if (!m.triangle_normals.empty()) {
                    if (b < be) std::memcpy(dst + b * 3, split.normals.data() + b * 3, (be - b) * 12);
                    for (std::size_t k = std::max(b, nv); k < e; ++k) std::memcpy(dst + k * 3, &split.copy_normals[(k - nv) * 3], 12);
                } else if (m.normals.empty()) {
                    std::fill(dst + b * 3, dst + e * 3, 0.0f);
                } else {
                    std::memcpy(dst + b * 3, p.normals().data() + b * 3, (e - b) * 12);
                }
            }
            if (rgba_dst) {
                std::uint8_t* dst = rgba_dst + vbase[i] * 4;
                if (has_vertex_colors(m)) {
                    if (b < be) std::memcpy(dst + b * 4, m.colors.data() + b * 4, (be - b) * 4);
                    for (std::size_t k = std::max(b, nv); k < e; ++k) std::memcpy(dst + k * 4, &m.colors[std::size_t(split.copy_of[k - nv]) * 4], 4);
                } else {
                    for (std::size_t k = b; k < e; ++k) std::memcpy(dst + k * 4, &m.color, 4);
                }
            }
        };
        auto index_task = [&, i, base](std::size_t b, std::size_t e) {
            if (!index_dst) return;
            std::uint32_t* dst = index_dst + cbase[i];
            if (!m.triangle_normals.empty()) {
                if (base)
                    for (std::size_t k = b * 3; k < e * 3; ++k) dst[k] += base;
            } else {
                const std::uint32_t* src = m.indices.data();
                const std::size_t c1 = p.flip ? 2 : 1, c2 = p.flip ? 1 : 2;
                for (std::size_t t = b; t < e; ++t) {
                    dst[t * 3] = base + src[t * 3];
                    dst[t * 3 + 1] = base + src[t * 3 + c1];
                    dst[t * 3 + 2] = base + src[t * 3 + c2];
                }
            }
        };
        const std::size_t total_v = nv + nc;
        if (total_v + ntri <= kPiece) {
            tasks.push_back([=] { vertex_task(0, total_v); index_task(0, ntri); });
        } else {
            for (std::size_t b = 0; b < total_v; b += kPiece) tasks.push_back([=] { vertex_task(b, std::min(total_v, b + kPiece)); });
            for (std::size_t b = 0; b < ntri; b += kPiece) tasks.push_back([=] { index_task(b, std::min(ntri, b + kPiece)); });
        }
        if (tris && face_colors)
            tasks.push_back([&, i] {
                bool exact;
                const GroupLoss gl = group_loss(m);
                inexact[i] = gl.inexact;
                boundaries[i] = gl.boundaries;
                Color* dst = out.face_colors.data() + cbase[i] / 3;
                for (const Run& run : colour_runs(m, exact)) dst = std::fill_n(dst, run.count, run.color);
            });
    }
    run_all(tasks, threads);
    const bool groups_inexact = std::find(inexact.begin(), inexact.end(), 1) != inexact.end();
    const bool boundaries_lost = std::find(boundaries.begin(), boundaries.end(), 1) != boundaries.end();
    if (groups_inexact) losses.add("groups", "overlapping or unordered face groups resolved to one colour per triangle");
    if (boundaries_lost) losses.add("group-boundaries", "adjacent face groups of equal colour are stored as one run of faces");
    out.lines = parts.lines;
    return out;
}

std::span<const float> finite(const std::vector<float>& v, std::deque<std::vector<float>>& keep, std::size_t& count) {
    std::size_t bad = 0;
    for (float x : v) bad += !std::isfinite(x);
    if (!bad) return v;
    count += bad;
    keep.push_back(v);
    for (float& x : keep.back())
        if (!std::isfinite(x)) x = 0.0f;
    return keep.back();
}

}  // namespace cadcore::enc
