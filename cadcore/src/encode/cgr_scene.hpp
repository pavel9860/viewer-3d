// The stored tessellation (formats/catia/tessellation.hpp) in either generation, in the node layout of the corpus files:
//   CFV2  the SceneGraph MainDataStream of a CGR and its SurfacicReps stream (formats/catia/cgr_document.hpp): a root node
//         over one group node, whose children are the polyline nodes (edges) and one geometry node per body.
//   CFV3  the Skeleton stream of a binary 3DXML representation (formats/catia/uvr_document.hpp): the root frame over one
//         group node per polyline node and per geometry node (the corpus nests groups as CATIA's product tree, which a
//         scene does not have); no SurfacicReps: every node's offset into it is 0.
#pragma once

#include <array>
#include <cstdint>
#include <span>
#include <vector>

#include "cadcore/scene.hpp"
#include "formats/catia/tessellation.hpp"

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
    std::vector<std::uint8_t> scene_graph, surfacic_reps;  // CFV3: the Skeleton, no SurfacicReps
    std::array<float, 6> box{};  // every point: minimum x y z, maximum x y z (zeros without points)
};

// Node values as CATIA computes them (tests/test_cgr.cpp compares the CFV2 ones with the corpus byte for byte): a framed node's
// header sphere from its points' bounding box in f32 (centre = min + (max - min) / 2, radius = |(max - min) / 2|), a
// geometry node's SurfacicReps box, and the point encoding (the prefix table, the point before the first being 0 0 0,
// when the words it saves take at least as many bytes as the table; raw floats otherwise). Throws
// EncodeError(Unsupported) when a node or stream would exceed the u32 lengths of the format. Triangles are written as
// strips (a strip continues only with its exact next triangle); a CFV3 strip ends where its length would not fit its field.
// CFV2 nodes are built in parallel; CFV3 ones in order (the bit stream runs through the whole stream).
Tessellation write_tessellation(const std::vector<Body>& bodies, const std::vector<EdgeRun>& edges, unsigned threads,
                                formats::catia::Generation generation = formats::catia::Generation::Cfv2);

}  // namespace cadcore::enc::cgr_file
