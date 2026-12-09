// Draco encoder (.drc, bitstream 2.2) — variants edgebreaker (default), sequential, lossless. The bitstream is written
// by codec/draco_encode.hpp; the rules are the ones src/formats/drc.cpp and codec/draco.hpp read.
//
// A Draco file holds one mesh or point cloud: POSITION, NORMAL and COLOR (RGBA uint8, normalized) per point. All meshes
// are merged into it (world space, tree order), as in PLY: meshes without normals get 0 0 0, without vertex colours the
// colour of their faces (each corner the colour of its triangle; a vertex shared by faces of different colours becomes
// one point per colour) or, for points, their mesh colour. Without triangles the file is a point cloud.
//   edgebreaker  EdgeBreaker connectivity; positions quantized to kPositionQuantizationBits bits per component over
//                the bounding box with parallelogram prediction (step = range / (2^bits - 1), a power of two), normals
//                to octahedral coordinates of kNormalQuantizationBits bits. Points with equal values are one point; a
//                triangle that would use one point twice gets a copy, so no triangle is lost. The triangles come back
//                in traversal order with their corners rotated (orientation kept); only points of triangles are stored.
//   sequential   the same quantization; connectivity as an index list: points and triangles keep their order.
//   lossless     sequential connectivity, positions and normals as float32: every value comes back bit for bit.
// Returned as losses (stable keys): node-tree, transforms, node-properties, unreferenced-meshes, units, warnings,
// empty-meshes, body-kind (collect()), mesh-boundaries, mesh-names, polylines, topology, normals, vertex-colors,
// groups, face-colors, non-finite (quantized: written as 0), position-quantization, normal-quantization; EdgeBreaker
// also face-order, point-clouds, unreferenced-vertices.
#include <cmath>
#include <cstring>
#include <unordered_map>

#include "codec/draco/quantization.hpp"
#include "codec/draco_encode.hpp"
#include "cadcore/error.hpp"
#include "encode/common.hpp"
#include "encode/encoders.hpp"

namespace cadcore::enc {
namespace {

enum class Variant { EdgeBreaker, Sequential, Lossless };

bool has_triangles(const Mesh& m) { return m.topology == Topology::Triangles && !m.indices.empty(); }

// The points and triangles written: one tuple per point (position, normal, colour).
struct Cloud {
    bool normals = false, colors = false;
    std::vector<float> xyz, nrm;
    std::vector<std::uint8_t> rgba;
    std::vector<std::uint32_t> faces;
    std::uint32_t points() const { return std::uint32_t(xyz.size() / 3); }
};

struct Tuple {
    const float* p;
    const float* n;  // null: 0 0 0
    Color c;
};

class Builder {
public:
    Builder(Cloud& out, bool dedup) : out_(out), dedup_(dedup) {}

    std::uint32_t add(const Tuple& t) {
        if (dedup_) {
            const Key k = key_of(t);
            if (auto it = index_.find(k); it != index_.end()) return it->second;
            const std::uint32_t id = push(t);
            index_.emplace(k, id);
            return id;
        }
        return push(t);
    }
    // A copy of point id (EdgeBreaker: a triangle uses a point once).
    std::uint32_t copy(std::uint32_t id) {
        out_.xyz.insert(out_.xyz.end(), {out_.xyz[id * 3], out_.xyz[id * 3 + 1], out_.xyz[id * 3 + 2]});
        if (out_.normals) out_.nrm.insert(out_.nrm.end(), {out_.nrm[id * 3], out_.nrm[id * 3 + 1], out_.nrm[id * 3 + 2]});
        if (out_.colors) out_.rgba.insert(out_.rgba.end(), {out_.rgba[id * 4], out_.rgba[id * 4 + 1], out_.rgba[id * 4 + 2], out_.rgba[id * 4 + 3]});
        return out_.points() - 1;
    }

private:
    struct Key {
        std::uint32_t w[7];
        bool operator==(const Key&) const = default;
    };
    struct Hash {
        std::size_t operator()(const Key& k) const {
            std::uint64_t h = 1469598103934665603ull;
            for (std::uint32_t x : k.w) h = (h ^ x) * 1099511628211ull;
            return std::size_t(h);
        }
    };
    Key key_of(const Tuple& t) const {
        Key k{};
        std::memcpy(k.w, t.p, 12);
        if (out_.normals && t.n) std::memcpy(k.w + 3, t.n, 12);
        if (out_.colors) std::memcpy(k.w + 6, &t.c, 4);
        return k;
    }
    std::uint32_t push(const Tuple& t) {
        out_.xyz.insert(out_.xyz.end(), t.p, t.p + 3);
        if (out_.normals) {
            if (t.n) out_.nrm.insert(out_.nrm.end(), t.n, t.n + 3);
            else out_.nrm.insert(out_.nrm.end(), {0.0f, 0.0f, 0.0f});
        }
        if (out_.colors) out_.rgba.insert(out_.rgba.end(), {t.c.r, t.c.g, t.c.b, t.c.a});
        return out_.points() - 1;
    }
    Cloud& out_;
    bool dedup_;
    std::unordered_map<Key, std::uint32_t, Hash> index_;
};

Color vertex_color(const Mesh& m, std::size_t v) { return {m.colors[v * 4], m.colors[v * 4 + 1], m.colors[v * 4 + 2], m.colors[v * 4 + 3]}; }

// The colour of every triangle as its face shows it (groups as colour_runs resolves them, else the mesh colour).
std::vector<Color> face_colors(const Mesh& m) {
    bool exact;
    std::vector<Color> out;
    out.reserve(m.triangle_count());
    for (const Run& r : colour_runs(m, exact)) out.insert(out.end(), r.count, r.color);
    return out;
}

bool non_default(const std::vector<Color>& cs) {
    for (const Color& c : cs)
        if (!(c == kDefaultColor)) return true;
    return false;
}

EncodeResult encode(const Scene& source, const EncodeOptions& options, Variant variant) {
    const VertexNormalScene vertex_normals(source);   // normals are stored per point
    const Scene& scene = vertex_normals.get();
    Losses losses;
    const Parts parts = collect(scene, losses);
    const bool edgebreaker = variant == Variant::EdgeBreaker, quantized = variant != Variant::Lossless;

    bool any_triangles = false;
    std::size_t point_parts = 0, bare_parts = 0, with_vertices = 0, named = 0;
    for (const Part& p : parts.meshes) {
        const Mesh& m = *p.mesh;
        if (m.positions.empty()) continue;
        ++with_vertices;
        named += !m.name.empty();
        any_triangles |= has_triangles(m);
        if (!has_triangles(m)) (m.topology == Topology::Points ? point_parts : bare_parts) += 1;
    }
    // EdgeBreaker stores the points of triangles only: meshes without triangles are left out when there are triangles.
    const bool triangles_only = edgebreaker && any_triangles;
    auto written = [&](const Mesh& m) { return !m.positions.empty() && (!triangles_only || has_triangles(m)); };
    std::size_t written_meshes = 0, with_normals = 0, with_colors = 0, face_colored = 0, inexact = 0, filled_colors = 0;
    for (const Part& p : parts.meshes) {
        const Mesh& m = *p.mesh;
        if (!written(m)) continue;
        ++written_meshes;
        with_normals += !m.normals.empty();
        with_colors += has_vertex_colors(m);
        if (has_triangles(m)) inexact += group_loss(m).inexact;
        face_colored += has_triangles(m) ? non_default(face_colors(m)) : !has_vertex_colors(m) && !(m.color == kDefaultColor);
    }
    Cloud cloud;
    cloud.normals = with_normals > 0;
    cloud.colors = with_colors + face_colored > 0;
    for (const Part& p : parts.meshes) {
        const Mesh& m = *p.mesh;
        if (!written(m) || has_vertex_colors(m)) continue;
        filled_colors += cloud.colors && !(has_triangles(m) ? non_default(face_colors(m)) : !(m.color == kDefaultColor));
    }

    if (!parts.lines.empty()) losses.add("polylines", std::to_string(parts.lines.size()) + " polylines not stored (Draco holds triangles and points)");
    if (with_vertices > 1) losses.add("mesh-boundaries", std::to_string(with_vertices) + " meshes merged into one point list");
    if (named) losses.add("mesh-names", std::to_string(named) + " mesh names not stored");
    if (cloud.normals && with_normals < written_meshes) losses.add("normals", "meshes without normals get 0 0 0 normals");
    if (filled_colors) losses.add("vertex-colors", std::to_string(filled_colors) + " meshes without vertex colours get their face or mesh colour (the default colour) as point colours");
    if (inexact) losses.add("groups", "overlapping or unordered face groups resolved to one colour per triangle");
    if (face_colored)
        losses.add("face-colors", std::to_string(face_colored) + " meshes have face or mesh colours: Draco has point colours only, so the corners of a triangle get its "
                                  "face colour (meshes with vertex colours keep those and lose their face colours), a point cloud gets its mesh colour");
    if (triangles_only) {
        if (point_parts) losses.add("point-clouds", std::to_string(point_parts) + " point clouds not stored (EdgeBreaker stores the points of triangles only)");
    } else if (bare_parts || (any_triangles && point_parts)) {
        losses.add("topology", any_triangles ? "point clouds and meshes without triangles share one point list with the triangles: they become points no triangle uses"
                                             : "meshes without triangles are read back as a point cloud");
    }

    // Points and triangles.
    Builder build(cloud, triangles_only);
    std::size_t unreferenced = 0;
    for (const Part& p : parts.meshes) {
        const Mesh& m = *p.mesh;
        if (m.positions.empty()) continue;
        const float* pos = p.positions().data();
        const float* nrm = m.normals.empty() ? nullptr : p.normals().data();
        const bool vcol = has_vertex_colors(m);
        auto tuple = [&](std::size_t v, Color c) { return Tuple{pos + v * 3, nrm ? nrm + v * 3 : nullptr, vcol ? vertex_color(m, v) : c}; };
        if (!has_triangles(m)) {
            if (triangles_only) {
                if (m.topology != Topology::Points) unreferenced += m.vertex_count();
                continue;
            }
            for (std::size_t v = 0; v < m.vertex_count(); ++v) build.add(tuple(v, m.color));
            continue;
        }
        const std::vector<Color> fc = cloud.colors && !vcol ? face_colors(m) : std::vector<Color>();
        std::vector<char> used(m.vertex_count(), 0);
        if (edgebreaker) {
            for (std::size_t t = 0; t < m.triangle_count(); ++t) {
                std::uint32_t id[3];
                for (std::size_t k = 0; k < 3; ++k) {
                    const std::size_t v = p.index(t, k);
                    used[v] = 1;
                    id[k] = build.add(tuple(v, fc.empty() ? m.color : fc[t]));
                    for (std::size_t j = 0; j < k; ++j)
                        if (id[j] == id[k]) id[k] = build.copy(id[k]);
                }
                cloud.faces.insert(cloud.faces.end(), id, id + 3);
            }
            for (char u : used) unreferenced += !u;
            continue;
        }
        // Sequential: the vertices as they are, or one point per (vertex, face colour) in order of first use followed by
        // the vertices no triangle uses.
        if (fc.empty()) {
            const std::uint32_t base = cloud.points();
            for (std::size_t v = 0; v < m.vertex_count(); ++v) build.add(tuple(v, m.color));
            for (std::size_t t = 0; t < m.triangle_count(); ++t)
                for (std::size_t k = 0; k < 3; ++k) cloud.faces.push_back(base + p.index(t, k));
            continue;
        }
        std::unordered_map<std::uint64_t, std::uint32_t> point_of;
        for (std::size_t t = 0; t < m.triangle_count(); ++t)
            for (std::size_t k = 0; k < 3; ++k) {
                const std::size_t v = p.index(t, k);
                used[v] = 1;
                std::uint32_t col;
                std::memcpy(&col, &fc[t], 4);
                const auto [it, fresh] = point_of.emplace(std::uint64_t(v) << 32 | col, 0);
                if (fresh) it->second = build.add(tuple(v, fc[t]));
                cloud.faces.push_back(it->second);
            }
        for (std::size_t v = 0; v < m.vertex_count(); ++v)
            if (!used[v]) build.add(tuple(v, m.color));
    }
    if (unreferenced) losses.add("unreferenced-vertices", std::to_string(unreferenced) + " vertices no triangle uses are not stored (EdgeBreaker stores the points of triangles)");

    codec::draco::EncodeSettings settings;
    settings.method = edgebreaker ? codec::draco::Method::EdgeBreaker : codec::draco::Method::Sequential;
    if (quantized) {
        settings.position_bits = codec::draco::kPositionQuantizationBits;
        settings.normal_bits = codec::draco::kNormalQuantizationBits;
        std::size_t non_finite = 0;
        for (auto* v : {&cloud.xyz, &cloud.nrm})
            for (float& x : *v)
                if (!std::isfinite(x)) { x = 0.0f; ++non_finite; }
        if (non_finite) losses.add("non-finite", std::to_string(non_finite) + " non-finite coordinates written as 0 (quantization needs finite values)");
        if (cloud.points())
            losses.add("position-quantization", "positions quantized to " + std::to_string(settings.position_bits) +
                                                    " bits per component over their bounding box (step: the box's largest extent / " +
                                                    std::to_string(codec::draco::max_quantized(settings.position_bits)) + ", rounded up to a power of two)");
        if (cloud.normals && cloud.points())
            losses.add("normal-quantization", "normals quantized to octahedral coordinates of " + std::to_string(settings.normal_bits) + " bits and read back as unit vectors");
    }
    codec::draco::EncodeInput in;
    in.num_points = cloud.points();
    in.positions = cloud.xyz.data();
    in.normals = cloud.normals ? cloud.nrm.data() : nullptr;
    in.colors = cloud.colors ? cloud.rgba.data() : nullptr;
    in.faces = std::move(cloud.faces);
    codec::draco::EncodeInfo info;
    Bytes bytes;
    try {
        bytes = codec::draco::encode(in, settings, &info);
    } catch (const DecodeError& e) {
        fail(EncodeErrorCode::Unsupported, e.what());
    }
    std::size_t moved = 0;
    for (std::size_t f = 0; f < info.face_source.size(); ++f) moved += info.face_source[f] != f || info.face_rotation[f] != 0;
    if (moved) losses.add("face-order", std::to_string(moved) + " of " + std::to_string(info.face_source.size()) + " triangles come back elsewhere in the list or starting at another corner (EdgeBreaker traversal order)");
    return {{{options.base_name + ".drc", std::move(bytes)}}, losses.take()};
}

class DrcEncoder final : public Encoder {
public:
    const EncoderInfo& info() const override {
        static const EncoderInfo i{"drc", "Draco compressed mesh (EdgeBreaker or sequential, quantized or lossless)", {"drc"}, {"edgebreaker", "sequential", "lossless"}};
        return i;
    }
    EncodeResult encode(const Scene& scene, const EncodeOptions& options) const override {
        if (options.variant.empty() || options.variant == "edgebreaker") return enc::encode(scene, options, Variant::EdgeBreaker);
        if (options.variant == "sequential") return enc::encode(scene, options, Variant::Sequential);
        if (options.variant == "lossless") return enc::encode(scene, options, Variant::Lossless);
        fail(EncodeErrorCode::UnknownVariant, "drc has no variant '" + options.variant + "'");
    }
};

}  // namespace

const Encoder& drc() {
    static const DrcEncoder e;
    return e;
}

}  // namespace cadcore::enc
