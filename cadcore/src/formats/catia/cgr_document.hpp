// The CATIA CGR document as stored: a V5_CFV2 store (catia/store_format.hpp) whose storages and streams are,
// in catalog (id) order, in all 24 CGRs of the corpus (one writer):
//
//   id  kind     name              parent  data
//    2  storage  "." + 32 hex      -       its children list
//    3  stream   MAIN              2       kMainStamp
//    4  storage  Describe          2       its children list
//    5  stream   Describe          4       kContainerStamp
//    6  stream   MainDataStream    4       kDescribeData
//    7  storage  Header            2       its children list
//    8  stream   Header            7       kContainerStamp
//    9  stream   MainDataStream    7       the header record (below)
//   10  storage  SceneGraph        2       its children list
//   11  stream   SceneGraph        10      kContainerStamp
//   12  stream   MainDataStream    10      the tessellation (catia/tessellation.hpp, CFV2)
//   13  stream   SurfacicReps      10      one record per framed node of the tessellation
//
// A storage's data lists its children by decreasing id: u32be byte length, u32be own id, u32be child count, then per
// child u32be entry length (14 + name bytes), u32be id, u16be kind, u32be name bytes, the name (UTF-16BE, 00 00
// terminated).
//
// Header record (63 bytes): ff u32le 62, bytes 8..11 of the root storage's 16-byte name, kHeaderFields, the bounding
// box of every point of the tessellation (f32 x 6: minimum x y z, maximum x y z), kHeaderTail.
//
// The tessellation is one root node (group node with byte 8 of its header set) over group nodes; the corpus has one
// group per body, whose first child is a polyline node holding the body's edges and whose other children are geometry
// nodes, one per face. A group node is  62 00 20 <header> ff ff 00 00 00 ff u32le n  and its n children, each preceded
// by 00; a framed node is  95 ff u32le length 00 20 <header> <lists>  followed by P1g offset of its SurfacicReps record.
// A node header (33 bytes): the tag, 00 00 00 01, u8 root, f32 radius, 4 zero bytes, f32 x3 centre, 4 zero bytes, where
// a framed node's sphere is its points' bounding box (centre = min + half extent, radius = |half extent|, f32
// arithmetic) and a group's is the sphere enclosing its children's spheres, merged in child order.
//
// SurfacicReps records (ff u32le length, length counted from the ff), in node order:
//   polyline node  9 zero bytes, kEdgeEntry per polyline
//   geometry node  15 zero bytes, f32 x3 box centre, f32 x3 half extent, f32 x3 centre and f32 radius of a sphere
//                  holding every point, 01  (61 bytes)
//
// The constants below are the same in all 24 files; their meaning is not established.
#pragma once

#include <cstddef>
#include <cstdint>

namespace cadcore::formats::catia::cgr {

inline constexpr char kSceneGraph[] = "SceneGraph";
inline constexpr char kMainDataStream[] = "MainDataStream";
inline constexpr char kSurfacicReps[] = "SurfacicReps";
inline constexpr char kDescribe[] = "Describe";
inline constexpr char kHeader[] = "Header";
inline constexpr char kMain[] = "MAIN";

inline constexpr std::uint8_t kContainerStamp[9] = {0x01, 0x56, 0xd0, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00};
inline constexpr std::uint8_t kMainStamp[9] = {0x01, 0x56, 0xd0, 0x10, 0x00, 0x01, 0x00, 0x00, 0x00};
inline constexpr std::uint8_t kDescribeData[19] = {0x56, 0xd0, 0x10, 0x00, 0x07, 0x00, 0x00, 0x00, 0x07, 0x00,
                                                   0x00, 0x00, 0xb1, 0x01, 0x0b, 0x01, 0x08, 0x02, 0x4f};

inline constexpr std::size_t kHeaderRecordBytes = 63;
inline constexpr std::uint8_t kHeaderFields[18] = {0x00, 0x01, 0x0a, 0xd7, 0x23, 0x3c, 0x00, 0x00, 0x80,
                                                   0x3f, 0x00, 0x0a, 0xd7, 0x23, 0x3c, 0x00, 0x01, 0x01};
inline constexpr std::uint8_t kHeaderTail[12] = {0x00, 0x00, 0x00, 0xff, 0, 0, 0, 0, 0, 0, 0, 0};

// Tessellation node classes and the two bytes before a node's tag.
inline constexpr std::uint8_t kGroupNode = 0x62, kFramedNode = 0x95;
inline constexpr std::uint8_t kNodeLead[2] = {0x00, 0x20};
inline constexpr std::uint8_t kChildLead = 0x00;

// Attribute flags of every face (0x20; with tess::kTransparent when its alpha is below 255, as CATParts mark it) and
// edge group (0) of the corpus. The solid flag of CATParts (tess::kSolid) is set on no CGR face.
inline constexpr std::uint8_t kFaceFlags = 0x20, kEdgeFlags = 0x00;

// SurfacicReps.
inline constexpr std::size_t kEdgeRecordZeros = 9, kFaceRecordZeros = 15, kFaceRecordBytes = 61;
inline constexpr std::uint8_t kEdgeEntry[7] = {0x52, 0, 0, 0, 0, 0, 0};
inline constexpr std::uint8_t kFaceRecordEnd = 0x01;

}  // namespace cadcore::formats::catia::cgr
