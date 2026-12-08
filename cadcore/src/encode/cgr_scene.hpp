// The tessellation of a CGR (the SceneGraph MainDataStream and its SurfacicReps stream), written in the CFV2 grammar
// the reader decodes (formats/catia/tessellation.hpp) and in the node layout of the corpus CGRs
// (formats/catia/cgr_document.hpp): a root node over one group node, whose children are the polyline nodes (edges)
// and one geometry node per body.
#pragma once

#include <array>
#include <cstdint>
#include <span>
#include <vector>

#include "cadcore/scene.hpp"

namespace cadcore::enc::cgr_file {

// One face of a geometry node: its triangles (point indices, 3 each; none may repeat an index) and colour.
struct Face {
    std::vector<std::uint32_t> triangles;
    Color color;
};

// A geometry node: its point list (x, y, z per point, finite), normals (x, y, z per point, or none) and faces, all
// flagged solid or not.
struct Body {
    std::span<const float> positions, normals;
    std::vector<Face> faces;
    bool solid = false;
};

// Polylines of one colour (x, y, z per point, finite).
struct EdgeRun {
    Color color;
    std::vector<std::span<const float>> polylines;
};

struct Tessellation {
    std::vector<std::uint8_t> scene_graph, surfacic_reps;
    std::array<float, 6> box{};  // every point: minimum x y z, maximum x y z (zeros without points)
};

// Node values as CATIA computes them (tests/test_cgr.cpp compares them with the corpus byte for byte): a framed node's
// header sphere from its points' bounding box in f32 (centre = min + (max - min) / 2, radius = |(max - min) / 2|), a
// geometry node's SurfacicReps box, and the point encoding (the prefix table, the point before the first being 0 0 0,
// when the words it saves take at least as many bytes as the table; raw floats otherwise). Throws
// EncodeError(Unsupported) when a node or stream would exceed the u32 lengths of the format.
Tessellation write_tessellation(const std::vector<Body>& bodies, const std::vector<EdgeRun>& edges, unsigned threads);

}  // namespace cadcore::enc::cgr_file
