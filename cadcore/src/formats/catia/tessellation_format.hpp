// Constants of the CATIA V5 stored-tessellation grammar (catia/tessellation.hpp), shared by the reader
// (formats/catia/tessellation.cpp) and the CGR writer (encode/cgr_scene.cpp).
#pragma once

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
inline constexpr std::uint8_t kSolid = 0x10, kTransparent = 0x80;

// CFV2 references: big-endian, of the fewest bytes that hold every index below `count`.
inline constexpr int cfv2_reference_bytes(std::uint32_t count) {
    return count < 0x100 ? 1 : count < 0x10000 ? 2 : count < 0x1000000 ? 3 : 4;
}

}  // namespace cadcore::formats::catia::tess
