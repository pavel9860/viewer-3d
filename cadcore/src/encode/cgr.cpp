// CATIA CGR encoder. The file is the V5_CFV2 store src/formats/cgr.cpp reads, laid out as all 24 CGRs of the corpus
// are (formats/catia/cgr_document.hpp; encode/cgr_store.cpp): the same storages, streams, catalog and data order, the
// tessellation in the CFV2 grammar (formats/catia/tessellation.hpp; encode/cgr_scene.cpp) under one root and one group
// node, polyline nodes first, then one geometry node per mesh instance.
//
// Scene mapping (what the decoder reads back):
//   - The node tree is flattened (encode/common.hpp collect): every mesh instance is one geometry node with the world
//     coordinates of all its points (x, y, z as f32, bit for bit; the prefix table when it saves a word, as CATIA does)
//     and one face per colour run (groups as stored, gaps in the mesh colour), each face its triangles in order as
//     triangle strips (a strip only continues with the exact next triangle, so order and first corners are kept).
//   - Colours are the faces' attributes: R G B A as stored, the transparency flag when A < 255.
//   - Polylines (world coordinates) are explicit point lists of polyline nodes, one group per run of equal colours
//     (at most 255 groups per node), in scene order.
// Not storable, returned as losses (tests/support/loss_model.cpp models each):
//   node-tree, transforms (applied), node-properties, unreferenced-meshes / unreferenced-polylines, units, warnings,
//   empty-meshes       as every flat format (collect)
//   body-kind          every face is written with the flags of the corpus faces (0x20, never the solid flag 0x10 of
//                      CATParts), which the decoder reads as a surface: solid and unmarked meshes come back as surfaces
//   mesh-names         the decoder names a body after its offset in the stream
//   normals            the per-point normal block of the corpus nodes is not written (its encoding is not established);
//                      the decoder reads no normals
//   vertex-colors      a face has one colour; a triangle takes its first corner's
//   groups             overlapping or unordered groups resolve to one colour per triangle (later groups win)
//   degenerate-triangles  a triangle that repeats a point index: the decoder drops it
//   unreferenced-vertices the points of a mesh with no (non-degenerate) triangle: a geometry node needs faces to be read
//   point-clouds       a geometry node is read only through its faces
//   non-finite         NaN and infinite world coordinates (the decoder refuses them) are written as 0
#include <cmath>
#include <deque>

#include "encode/cgr_scene.hpp"
#include "encode/cgr_store.hpp"
#include "encode/common.hpp"
#include "encode/encoders.hpp"

namespace cadcore::enc {
namespace {

// `v` itself, or a copy in `keep` with every non-finite value set to 0 (counted in `count`).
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

class CgrEncoder final : public Encoder {
public:
    const EncoderInfo& info() const override {
        static const EncoderInfo i{"cgr", "CATIA CGR (V5 display tessellation)", {"cgr"}, {}};
        return i;
    }

    EncodeResult encode(const Scene& scene, const EncodeOptions& options) const override {
        if (!options.variant.empty()) fail(EncodeErrorCode::UnknownVariant, "cgr has no variant '" + options.variant + "'");
        Losses losses;
        const Parts parts = collect(scene, losses, true);
        std::deque<std::vector<float>> zeroed;
        std::size_t non_finite = 0, not_surface = 0, named = 0, with_normals = 0, clouds = 0, bare = 0, degenerate = 0, vertex_colored = 0, inexact = 0;
        std::vector<cgr_file::Body> bodies;
        for (const Part& p : parts.meshes) {
            const Mesh& m = *p.mesh;
            named += !m.name.empty();
            if (m.topology == Topology::Points) {
                clouds += !m.positions.empty();
                continue;
            }
            if (m.positions.empty()) continue;  // empty-meshes (collect)
            std::vector<Run> runs;
            if (has_vertex_colors(m)) {
                ++vertex_colored;
                bool varying;
                const std::vector<Color> tc = triangle_colors(m, varying);
                for (std::uint32_t t = 0; t < tc.size(); ++t) {
                    if (!runs.empty() && runs.back().color == tc[t]) ++runs.back().count;
                    else runs.push_back({t, 1, tc[t]});
                }
            } else {
                bool exact;
                runs = colour_runs(m, exact);
                inexact += !exact;
            }
            cgr_file::Body b;
            for (const Run& r : runs) {
                cgr_file::Face f{{}, r.color};
                f.triangles.reserve(std::size_t(r.count) * 3);
                for (std::size_t t = r.first; t < std::size_t(r.first) + r.count; ++t) {
                    const std::uint32_t a = p.index(t, 0), b2 = p.index(t, 1), c = p.index(t, 2);
                    if (a == b2 || b2 == c || a == c) { ++degenerate; continue; }
                    f.triangles.insert(f.triangles.end(), {a, b2, c});
                }
                if (!f.triangles.empty()) b.faces.push_back(std::move(f));
            }
            if (b.faces.empty()) { ++bare; continue; }
            not_surface += m.kind != BodyKind::Surface;
            with_normals += !m.normals.empty();
            b.positions = finite(p.positions(), zeroed, non_finite);
            bodies.push_back(std::move(b));
        }
        std::vector<cgr_file::EdgeRun> edges;
        for (const Line& l : parts.lines) {
            if (edges.empty() || !(edges.back().color == l.color)) edges.push_back({l.color, {}});
            edges.back().polylines.push_back(finite(l.points, zeroed, non_finite));
        }

        if (not_surface) losses.add("body-kind", std::to_string(not_surface) + " meshes are solid or unmarked; every CGR face is read back as a surface face");
        if (named) losses.add("mesh-names", std::to_string(named) + " mesh names not stored (the decoder names a body after its offset)");
        if (with_normals) losses.add("normals", std::to_string(with_normals) + " meshes have normals; the CGR normal block is not written (the decoder reads none)");
        if (vertex_colored) losses.add("vertex-colors", std::to_string(vertex_colored) + " meshes have vertex colours; a face has one colour, a triangle takes its first corner's");
        if (inexact) losses.add("groups", std::to_string(inexact) + " meshes have overlapping or unordered groups: one colour per triangle, later groups win");
        if (degenerate) losses.add("degenerate-triangles", std::to_string(degenerate) + " triangles repeat a point index; the decoder drops them");
        if (bare) losses.add("unreferenced-vertices", std::to_string(bare) + " meshes have points but no triangle to show them; not written");
        if (clouds) losses.add("point-clouds", std::to_string(clouds) + " point clouds not stored (a geometry node is read through its faces)");
        if (non_finite) losses.add("non-finite", std::to_string(non_finite) + " NaN or infinite world coordinates written as 0 (the decoder refuses them)");

        cgr_file::Tessellation t = cgr_file::write_tessellation(bodies, edges, options.threads);
        cgr_file::Document d{std::move(t.scene_graph), std::move(t.surfacic_reps), t.box};
        EncodeResult r;
        r.files.push_back({options.base_name + ".cgr", cgr_file::write_store(d)});
        r.losses = losses.take();
        return r;
    }
};

}  // namespace

const Encoder& cgr() {
    static const CgrEncoder e;
    return e;
}

}  // namespace cadcore::enc
