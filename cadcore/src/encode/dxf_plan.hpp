// What a DXF file holds of a scene, decided before any text is written: the block graph (BLOCK / INSERT), the entities of each
// block, the colour runs of the meshes, the names the file gives, and the losses that follow (see dxf.cpp for the mapping).
#pragma once

#include <cstdint>
#include <string>
#include <vector>

#include "encode/common.hpp"
#include "formats/dxf/transform.hpp"

namespace cadcore::enc::dxf_file {

constexpr std::uint32_t kNone = 0xFFFFFFFFu;

struct Insert {
    std::uint32_t block;                     // index into Plan::blocks
    formats::autocad::InsertPlacement place;
};

// The content of a block (blocks[0] is the model space: its content is the ENTITIES section).
struct Block {
    std::string name;                        // as written: unique ignoring case (the model space has none)
    std::uint32_t tri = kNone;               // scene mesh written as MESH entities (one per colour run)
    std::uint32_t pts = kNone;               // scene mesh written as POINT entities
    std::vector<std::uint32_t> lines;        // scene polylines written as 3D POLYLINE entities
    std::vector<Insert> inserts;             // INSERT entities, in order
};

// A written mesh: the colour of each run of triangles (adjacent equal colours merged) and finite coordinates.
struct MeshData {
    std::vector<Run> runs;
    const float* pos = nullptr;
    std::vector<float> fixed;                // the coordinates with NaN / infinity set to 0, only when the mesh has some
};
struct LineData {
    const float* pos = nullptr;
    std::vector<float> fixed;
};

struct Plan {
    std::vector<Block> blocks;
    std::vector<std::uint32_t> order;        // blocks 1.. in the order they are defined (parents before the blocks they insert)
    std::vector<MeshData> meshes;            // by scene mesh index (written meshes only)
    std::vector<LineData> lines;             // by scene polyline index
    int insunits = 4;
};

// Throws EncodeError(InvalidScene) for an invalid scene and EncodeError(Unsupported) when blocks nest deeper than the decoder reads.
Plan make_plan(const Scene& scene, Losses& losses);

// A name as a block name: characters the DXF Reference forbids in names (control characters, < > / \ " : ; ? * | , = `),
// bytes that are not UTF-8, and blanks at either end become '_'; an empty name becomes "unnamed". Sets `changed`.
std::string block_name(const std::string& name, bool& changed);

// Group 440 of a colour with alpha (0x02000000 | alpha); only used when alpha is not 255.
constexpr std::uint32_t transparency_of(Color c) { return 0x02000000u | c.a; }

}  // namespace cadcore::enc::dxf_file
