// Scene equality for encode -> decode cycles: reports the first difference (or all, up to a limit)
// with the path of the attribute, exact or within a tolerance per attribute class.
//
//   CompareOptions o;                       // defaults: everything exact
//   o.position = 1e-5; o.triangle_set = true;
//   if (auto d = first_difference(before, after, o)) FAIL << d->path << ": " << d->detail;
//
// Attributes: mesh name / kind / topology / positions / normals / vertex colours / indices / groups
// / default colour, polylines, node tree (names, transforms, mesh and polyline references,
// children, properties), unit, warnings, notes, format. Each class can be switched off, so a pair
// table states exactly which attributes a format is allowed to lose.
#pragma once

#include <optional>
#include <string>
#include <vector>

#include "cadcore/scene.hpp"

namespace testsupport {

enum class MessageRule {
    Ignore,   // not compared
    Equal,    // the same messages (as multisets)
    NoneInB   // the second scene has no messages (a lossless decode of an encoder's output)
};

struct CompareOptions {
    // tolerances; 0 = exact (== on the stored values)
    double position = 0;   // absolute, scene units
    double normal = 0;     // absolute, per component
    double transform = 0;  // absolute, per matrix entry
    double unit = 0;       // relative, unit_to_mm
    int color = 0;         // per channel, 0..255

    // Indexed comparison (default) requires the same vertices, indices and groups in the same order.
    // triangle_set compares each mesh as a set of coloured triangles (corner order may rotate,
    // orientation is kept) or point set, ignoring vertex/face order and the way colour is stored
    // (group, vertex colour or mesh colour); normals, groups and indices are not compared then.
    bool triangle_set = false;
    // Ordered, per corner: triangle t's corner c must have the same position, normal and vertex colour
    // in both scenes (two meshes that differ only in vertex sharing and vertex order are equal); group
    // ranges and colours are compared as stored. Ignored when triangle_set is set.
    bool expand_vertices = false;
    bool triangle_colors = true;  // triangle_set only: colours are part of the match (false for formats that store none)

    bool names = true;          // mesh, node and polyline names
    bool kinds = true;          // Mesh::kind and Mesh::topology
    bool normals = true;
    bool vertex_colors = true;
    bool groups = true;
    bool mesh_color = true;     // Mesh::color and Polyline::color
    bool polylines = true;
    bool unit_check = true;     // compare Scene::unit_to_mm (tolerance: `unit`)
    bool tree = true;           // node transforms, references, children
    bool properties = true;
    bool format = false;        // Scene::format (the decoder's name, usually differs)
    MessageRule warnings = MessageRule::Equal;
    MessageRule notes = MessageRule::Ignore;
};

struct Difference {
    std::string path;    // e.g. "meshes[2].positions[17]"
    std::string detail;  // e.g. "1.5 vs 1.5000001 (tolerance 0)"
};

// The first difference in the order: format, unit, meshes (in index order), polylines, nodes,
// warnings, notes.
std::optional<Difference> first_difference(const cadcore::Scene& a, const cadcore::Scene& b, const CompareOptions& options);

// Up to `limit` differences (at most a few per attribute list), same order.
std::vector<Difference> differences(const cadcore::Scene& a, const cadcore::Scene& b, const CompareOptions& options, std::size_t limit = 20);

std::string to_string(const Difference& d);

// The colour triangle `t` of the mesh has as its format stored it: its group, else the first
// vertex's colour, else the mesh colour.
cadcore::Color triangle_color(const cadcore::Mesh& mesh, std::size_t t);

}  // namespace testsupport
