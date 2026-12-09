// The binary representation of a 3DXML archive (ReferenceRep format="UVR" version="1.0", a .3DRep file) as stored: a
// V5_CFV3 store (catia/store_format.hpp) whose storages and streams are, in catalog (id) order, in all 20 binary .3DReps
// of the corpus (one writer; the one representation without tessellation has no SurfacicReps and the ids after it are
// one less):
//
//   id  kind     name                    parent  data
//    2  storage  "." + 32 hex            -       its children list (catia/cgr_document.hpp)
//    3  stream   MAIN                    2       kStamp
//    4  stream   Options                 2       kOptions
//    5  stream   Skeleton                2       the tessellation (catia/tessellation.hpp, CFV3)
//    6  stream   SurfacicReps            2       records of CATIA's analytic B-rep, keyed by B-rep persistent tags
//    7  storage  Applicative Containers  2       none (size 0, no segment)
//    8  stream   Applicative Containers  7       kStamp
//    9  stream   MainDataStream          7       kMainData
//   10  storage  V4V5_FDT                7       none
//   11  stream   V4V5_FDT                10      kStamp
//
// Store (differences from the CFV2 store of a CGR, encode/cgr_store.cpp): the catalog is split, its first
// kCatalogHead bytes at 0x40 and the rest at the header's catalog offset (header length = that rest); the data starts
// after part 1, at kDataStart. Catalog header after the block name: 4e, u16 1000, u16 0x40, u16 kCatalogField (12 in
// all 20 files, with 9 and 10 entries), u16 entry count, u16 last id, u32 (root storage's data offset - kDataStart),
// u32 (catalog offset + total catalog length), zeros to byte 64. A descriptor is u32 parent and the 20 bytes a record
// repeats from +10; a record is u32 length, u32 id, u16 kind, u32 kind, u32 size, u32 0, FILETIME (u32be low, u32be
// high), u32 segment count, the segments (34 bytes without one, 54 with one). Only the root storage has data.
//
// Skeleton (the tessellation, catia/tessellation.hpp, Generation::Cfv3):
//   a3 ff u32le length 00 00 <root header> ff 03 01 00 00 ff u32le n, then n children each preceded by 00, then
//   00 00 80 3f; the length + 1 = stream length - 1.
//   A group node is  62 00 <lead> <header> ff 03 01 00 00 ff u32le n  and its n children, each preceded by 00; a framed
//   node is  95 ff u32le length 00 <lead> <header> <lists>  followed by the P1g offset of its SurfacicReps record. The
//   lead of a geometry node is kLeadSurface or kLeadSolid, as the body of the part's CATPart (2728 and 17 corpus nodes);
//   the faces of a solid body carry tess::kSolid.
//   Node header (33 bytes, as in a CGR): the tag, 00 00 00 01, u8, f32 radius, f32 (kRootField in the root frame, 0
//   elsewhere), f32 x3 centre, u32 (kRootId in the root frame; a number of CATIA's own elsewhere).
//   Edges: polyline groups with the attribute flags kEdgeFlags and kind tess::kEdgeAttribute.
#pragma once

#include <cstddef>
#include <cstdint>

namespace cadcore::formats::catia::uvr {

inline constexpr char kMain[] = "MAIN";
inline constexpr char kOptions[] = "Options";
inline constexpr char kSkeleton[] = "Skeleton";
inline constexpr char kSurfacicReps[] = "SurfacicReps";
inline constexpr char kApplicativeContainers[] = "Applicative Containers";
inline constexpr char kMainDataStream[] = "MainDataStream";
inline constexpr char kFdt[] = "V4V5_FDT";

inline constexpr std::uint8_t kStamp[9] = {0x01, 0x1a, 0xd0, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00};
inline constexpr std::uint8_t kOptionsData[2] = {0x06, 0x02};
inline constexpr std::uint8_t kMainData[5] = {0xff, 0x00, 0x00, 0x00, 0x00};

inline constexpr std::size_t kCatalogHead = 0x1c0;
inline constexpr std::size_t kDataStart = 0x40 + kCatalogHead;
inline constexpr std::uint16_t kCatalogField = 12;

// Skeleton.
inline constexpr std::uint8_t kRootFrame = 0xa3;
inline constexpr std::uint8_t kRootLead[2] = {0x00, 0x00};
inline constexpr std::uint8_t kGroupToken[5] = {0xff, 0x03, 0x01, 0x00, 0x00};
inline constexpr std::uint8_t kLeadSurface = 0x20, kLeadSolid = 0x30;
inline constexpr float kRootField = 11.0f;   // in all 19 root frames; meaning not established
inline constexpr std::uint32_t kRootId = 2;  // in all 19 root frames
inline constexpr std::uint8_t kTail[4] = {0x00, 0x00, 0x80, 0x3f};
inline constexpr std::uint8_t kEdgeFlags = 0x10;

}  // namespace cadcore::formats::catia::uvr
