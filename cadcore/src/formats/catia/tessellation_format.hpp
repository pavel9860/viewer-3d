// Constants of the CATIA V5 stored-tessellation grammar (catia/tessellation.hpp), shared by the reader
// (formats/catia/tessellation.cpp) and the CGR writer (encode/cgr_scene.cpp).
#pragma once

#include <algorithm>
#include <bit>
#include <cmath>
#include <cstddef>
#include <cstdint>

namespace cadcore::formats::catia::tess {

// Every scene-graph node starts with this tag; the list token sits kTokenAt bytes after it.
inline constexpr std::uint8_t kNodeTag[4] = {0x04, 0x04, 0xfd, 0xff};
inline constexpr std::size_t kTokenAt = 33;
// A framed node is preceded by  ff u32le length 00 <type>  (the length counted from the ff byte).
inline constexpr std::size_t kFrameBytes = 7;
inline constexpr std::uint8_t kFrame = 0xff;
// List token at kTokenAt:  ff ff <0 (CGR) or 2 (3DXML)> 00 <lists>  with lists = kGeometryLists (a point list and a
// face list follow) or 0, then kLongCount + u32le child count (group nodes) or a face list (polyline nodes).
inline constexpr std::uint8_t kListToken[2] = {0xff, 0xff};
inline constexpr std::uint8_t kGeometryLists = 1;

// P1g count: one byte below kLongCount, else kLongCount + u32le.
inline constexpr std::uint8_t kLongCount = 0xff;

// Point list encodings (CFV2: a byte; CFV3: one bit).
inline constexpr std::uint8_t kPointsTable = 0;  // 2-bit prefix table over the points, then the words
inline constexpr std::uint8_t kPointsRaw = 1;    // f32[3 count]
// Opcodes of the prefix table: what a point stores of x, y, z (the rest is the previous point's).
inline constexpr int kOpXyz = 0, kOpRepeat = 1, kOpZ = 2, kOpYz = 3;
inline constexpr int kOpWords[4] = {3, 0, 1, 2};

// Facet record: 01 <kRecordMarker | kinds> [P1g count per kind] ff u32le n [f32 x3 normal] ...
inline constexpr std::uint8_t kRecordStart = 0x01;
inline constexpr std::uint8_t kRecordMarker = 0x40;
inline constexpr std::uint8_t kTriangles = 0x01, kStrips = 0x02, kFans = 0x04, kPlaneNormal = 0x08;

// Group of a face list: <attribute mode> <type> P1g items.
inline constexpr std::uint8_t kPerGroup = 1, kPerItem = 2;   // attribute modes
inline constexpr std::uint8_t kFacetGroup = 0x0a;             // types 0..2: polylines
inline constexpr std::uint8_t kPolylineGroup = 0x01;
inline constexpr std::uint8_t kIndexedPolyline = 0x02, kExplicitPolyline = 0x03;
inline constexpr std::uint8_t kExplicitPoints = 0x01;         // after an explicit polyline's length

// Attribute: <flags> <kind> 04 ff A B G R.
inline constexpr std::uint8_t kFaceAttribute = 0x04, kEdgeAttribute = 0x24;
inline constexpr std::uint8_t kAttributeTail[2] = {0x04, 0xff};
// Face flags: kFaceBase is set on every face of the CGR, CATPart and 3DXML corpus (meaning not established); kSolid marks
// the faces of a solid body, kTransparent a colour with alpha below 255. No other bit occurs.
inline constexpr std::uint8_t kFaceBase = 0x20, kSolid = 0x10, kTransparent = 0x80;

// Normal block after the point list, when normal_count = count:  P1g m, i16le[m], ceil(count / 2) bytes of 4-bit codes,
// point i in the low nibble of byte i / 2 for even i, the high nibble for odd i (padding nibble 0).
//   code 0..5   the normal's largest component is axis code / 2 (x, y, z), positive for even codes; the point takes the
//               next two words: the other two components in axis order, each as trunc(v * kNormalScale); the largest
//               is sqrt(1 - a^2 - b^2) with the code's sign
//   code 6..11  exactly the axis (code - 6) / 2, positive for even codes; no words
// Verified on the 3423 nodes of the CGR corpus: m = 2 * (codes below 6) in every node; every word is within
// +-23169 (= trunc(32767 / sqrt 2): the components beside the largest); 0.5 is stored as 16383 and -0.5 as -16383
// (truncation toward zero, 32767 as scale); no point with codes 0..5 has both words 0 (those are codes 6..11).
inline constexpr std::uint8_t kNormalAxis = 6;  // first exact-axis code
inline constexpr float kNormalScale = 32767.0f;

struct NormalCode {
    std::uint8_t code;
    std::int16_t a, b;  // words (codes below kNormalAxis)
};

// Axis order of the two words of a code below kNormalAxis.
inline constexpr int kNormalMinor[3][2] = {{1, 2}, {0, 2}, {0, 1}};

inline void decode_normal(std::uint8_t code, std::int16_t a, std::int16_t b, float out[3]) {
    out[0] = out[1] = out[2] = 0.0f;
    if (code >= kNormalAxis) {
        out[(code - kNormalAxis) / 2] = code % 2 ? -1.0f : 1.0f;
        return;
    }
    const int axis = code / 2;
    const float u = float(a) / kNormalScale, v = float(b) / kNormalScale;
    out[kNormalMinor[axis][0]] = u;
    out[kNormalMinor[axis][1]] = v;
    const float major = std::sqrt(std::fmax(0.0f, 1.0f - u * u - v * v));
    out[axis] = code % 2 ? -major : major;
}

// The code of a normal: its direction (n / |n|, in f32), the largest component's axis (the first of equal ones), the
// others truncated; an exact axis when both truncate to 0. A zero or non-finite normal has no direction: +z.
inline NormalCode encode_normal(const float n[3]) {
    const float len = std::sqrt(n[0] * n[0] + n[1] * n[1] + n[2] * n[2]);
    if (!(len > 0.0f) || !std::isfinite(len)) return {std::uint8_t(kNormalAxis + 4), 0, 0};
    const float u[3] = {n[0] / len, n[1] / len, n[2] / len};
    int axis = 0;
    for (int k = 1; k < 3; ++k)
        if (std::fabs(u[k]) > std::fabs(u[axis])) axis = k;
    const std::uint8_t sign = u[axis] < 0.0f ? 1 : 0;
    const auto a = std::int16_t(u[kNormalMinor[axis][0]] * kNormalScale), b = std::int16_t(u[kNormalMinor[axis][1]] * kNormalScale);
    if (a == 0 && b == 0) return {std::uint8_t(kNormalAxis + 2 * axis + sign), 0, 0};
    return {std::uint8_t(2 * axis + sign), a, b};
}

// CFV2 references: big-endian, of the fewest bytes that hold every index below `count`.
inline constexpr int cfv2_reference_bytes(std::uint32_t count) {
    return count < 0x100 ? 1 : count < 0x10000 ? 2 : count < 0x1000000 ? 3 : 4;
}

// CFV3 lengths and references of a node of `count` points: fields of bit_width(count) bits (at least 1), LSB first, from
// the stream-wide bit stream, refilled with a u32le word at the byte position where the reader stands when it runs out.
inline constexpr int cfv3_field_bits(std::uint32_t count) { return std::max(1, int(std::bit_width(count))); }

}  // namespace cadcore::formats::catia::tess
