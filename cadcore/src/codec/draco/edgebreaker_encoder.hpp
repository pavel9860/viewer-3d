// EdgeBreaker connectivity encoder (standard traversal, bitstream 2.2): the inverse of
// decode_edgebreaker_connectivity for meshes without attribute seams.
#pragma once

#include <cstdint>
#include <vector>

#include "codec/draco/corner_table.hpp"
#include "codec/draco/writer.hpp"

namespace cadcore::codec::draco {

struct EdgebreakerEncoding {
    // The connectivity as the decoder rebuilds it: face f and corner 3 f of this table are the decoder's face f and corner
    // 3 f (the same table up to vertex numbering), so a traversal of it visits the vertices in the decoder's order.
    CornerTable table;
    std::vector<std::uint32_t> vertex_point;  // table vertex -> input point (a point on several surface sheets has several vertices)
    std::vector<std::uint32_t> face_source;   // decoded face -> input face
    std::vector<std::uint8_t> face_rotation;  // decoded corner 3 f + k is input corner 3 face_source[f] + (face_rotation[f] + k) % 3
};

// `faces`: three distinct point ids (< num_points) per face. Edges shared by exactly two consistently oriented faces
// connect them; any other edge is a boundary, and a point whose faces form several fans becomes one vertex per fan.
// Writes everything from the traversal type to the start-face configurations.
EdgebreakerEncoding encode_edgebreaker_connectivity(Writer& w, const std::vector<std::uint32_t>& faces, std::uint32_t num_points);

}  // namespace cadcore::codec::draco
