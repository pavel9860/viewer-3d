// Draco bitstream enumerations and limits shared by the decoder and the encoder (names as in the
// bitstream specification).
#pragma once

#include <cstdint>

namespace cadcore::codec::draco {

// Header.
constexpr int POINT_CLOUD = 0, TRIANGULAR_MESH = 1;
constexpr int MESH_SEQUENTIAL_ENCODING = 0, MESH_EDGEBREAKER_ENCODING = 1;
constexpr int POINT_CLOUD_SEQUENTIAL_ENCODING = 0, POINT_CLOUD_KD_TREE_ENCODING = 1;
constexpr int METADATA_FLAG_MASK = 0x8000;
constexpr int kMaxMajor = 2, kMaxMeshMinor = 2, kMaxPointCloudMinor = 3;

// Sequential connectivity.
constexpr int SEQUENTIAL_COMPRESSED_INDICES = 0, SEQUENTIAL_UNCOMPRESSED_INDICES = 1;

// EdgeBreaker.
constexpr int TOPOLOGY_C = 0, TOPOLOGY_S = 1, TOPOLOGY_L = 3, TOPOLOGY_R = 5, TOPOLOGY_E = 7;
constexpr int kSymbolToTopology[5] = {TOPOLOGY_C, TOPOLOGY_S, TOPOLOGY_L, TOPOLOGY_R, TOPOLOGY_E};
constexpr int EDGEBREAKER_STANDARD = 0, EDGEBREAKER_PREDICTIVE = 1, EDGEBREAKER_VALENCE = 2;
constexpr int LEFT_FACE_EDGE = 0, RIGHT_FACE_EDGE = 1;

// Attribute decoders.
constexpr int MESH_VERTEX_ATTRIBUTE = 0, MESH_CORNER_ATTRIBUTE = 1;
constexpr int TRAVERSAL_DEPTH_FIRST = 0, TRAVERSAL_PREDICTION_DEGREE = 1;
constexpr int SEQ_GENERIC = 0, SEQ_INTEGER = 1, SEQ_QUANTIZATION = 2, SEQ_NORMALS = 3;
constexpr int PREDICTION_NONE = -2, PREDICTION_DIFFERENCE = 0, PARALLELOGRAM = 1, MULTI_PARALLELOGRAM = 2,
              TEX_COORDS_DEPRECATED = 3, CONSTRAINED_MULTI_PARALLELOGRAM = 4, TEX_COORDS_PORTABLE = 5,
              GEOMETRIC_NORMAL = 6, NUM_PREDICTION_SCHEMES = 7;
constexpr int TRANSFORM_NONE = -1, TRANSFORM_WRAP = 1, TRANSFORM_OCTAHEDRON = 2, TRANSFORM_OCTAHEDRON_CANONICALIZED = 3,
              NUM_TRANSFORMS = 4;

// Attribute types (GeometryAttribute::Type) and data types (DataType).
constexpr int ATT_POSITION = 0, ATT_NORMAL = 1, ATT_COLOR = 2, ATT_TEX_COORD = 3, ATT_GENERIC = 4;
constexpr int kNumNamedAttributeTypes = 9;  // POSITION .. WEIGHTS
constexpr int DT_INT8 = 1, DT_UINT8 = 2, DT_INT16 = 3, DT_UINT16 = 4, DT_INT32 = 5, DT_UINT32 = 6, DT_INT64 = 7, DT_UINT64 = 8,
              DT_FLOAT32 = 9, DT_FLOAT64 = 10, DT_BOOL = 11;

// Symbol coding (DecodeSymbols).
constexpr int TAGGED_SYMBOLS = 0, RAW_SYMBOLS = 1;
constexpr int kMaxRawSymbolBitLength = 18;
constexpr int kTagBitLength = 5;  // unique-symbol bit length of the tag coder

// rANS / rABS.
constexpr std::uint32_t kIoBase = 256;
constexpr std::uint32_t kAnsLBase = 4096;  // rABS
constexpr std::uint32_t kP8Precision = 256;

// Precision (in bits) of the rANS symbol coder for an alphabet of the given bit length.
constexpr int rans_precision_bits(int unique_symbols_bit_length) {
    const int unclamped = (3 * unique_symbols_bit_length) / 2;
    return unclamped < 12 ? 12 : unclamped > 20 ? 20 : unclamped;
}

// Index of the highest set bit; -1 for 0.
constexpr int most_significant_bit(std::uint32_t n) {
    int msb = -1;
    while (n) { ++msb; n >>= 1; }
    return msb;
}

// Signed value as the unsigned symbol the integer coders store (ConvertSymbolToSignedInt inverted).
constexpr std::uint32_t zigzag(std::int32_t v) { return v < 0 ? (std::uint32_t(-(v + 1)) << 1) | 1u : std::uint32_t(v) << 1; }
constexpr std::int32_t unzigzag(std::uint32_t u) { return (u & 1) ? -std::int32_t(u >> 1) - 1 : std::int32_t(u >> 1); }

}  // namespace cadcore::codec::draco
