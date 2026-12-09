// Draco geometry bitstream encoder (bitstream 2.2), the inverse of draco.hpp for the forms it writes:
//  * a point cloud (sequential) when there are no faces;
//  * a mesh with sequential connectivity (rANS-coded index deltas) that keeps every point and the face order;
//  * a mesh with EdgeBreaker connectivity (standard traversal): only points used by faces are stored, the faces come
//    back in traversal order with their corners rotated (orientation kept), see EncodeInfo.
// Attributes, in one attribute decoder: POSITION, then NORMAL and COLOR when given. Positions and normals are float32
// as they are (generic coding) or quantized: positions to `position_bits` per component over their bounding box
// (draco/quantization.hpp), normals to octahedral coordinates of `normal_bits` (draco/octahedron.hpp). Colours are
// RGBA uint8, normalized, stored exactly. Integer values are predicted (parallelogram on EdgeBreaker meshes,
// difference otherwise) with the wrap transform and rANS-coded.
#pragma once

#include <cstdint>
#include <vector>

#include "cadcore/encode.hpp"

namespace cadcore::codec::draco {

struct EncodeInput {
    std::uint32_t num_points = 0;
    const float* positions = nullptr;      // 3 per point
    const float* normals = nullptr;        // 3 per point, or null
    const std::uint8_t* colors = nullptr;  // RGBA per point, or null
    std::vector<std::uint32_t> faces;      // 3 per triangle; empty = point cloud. EdgeBreaker: three distinct points per face
};

enum class Method { Sequential, EdgeBreaker };

struct EncodeSettings {
    Method method = Method::EdgeBreaker;
    int position_bits = 0;  // 0: float32 values; else 1..30
    int normal_bits = 0;    // 0: float32 values; else 2..30
};

struct EncodeInfo {
    // EdgeBreaker: decoded face f is input face face_source[f], its corner k the input corner (face_rotation[f] + k) % 3.
    std::vector<std::uint32_t> face_source;
    std::vector<std::uint8_t> face_rotation;
};

// Throws DecodeError-style failures (Malformed / Unsupported) on input it cannot write; non-finite values must not be
// quantized (the caller replaces them).
Bytes encode(const EncodeInput& in, const EncodeSettings& settings, EncodeInfo* info = nullptr);

}  // namespace cadcore::codec::draco
