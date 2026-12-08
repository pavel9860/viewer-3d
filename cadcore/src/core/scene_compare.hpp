// Scene equality for encode -> decode cycles (internal module of the library; the tests and cadcli link it): reports the first difference (or all, up to a limit)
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
#include <string_view>
#include <string>
#include <vector>

#include "cadcore/scene.hpp"

namespace cadcore::compare {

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
    // With expand_vertices: false when the format stores triangles in an order of its own and starts each at any of
    // its corners (orientation kept): the triangles of both meshes are then compared in a canonical order (each rotated
    // to its smallest corner sequence, then sorted by value), so the values must match exactly to pair up.
    bool face_order = true;
    bool triangle_colors = true;  // triangle_set only: colours are part of the match (false for formats that store none)

    bool names = true;          // mesh, node and polyline names
    bool mesh_names = true;     // mesh names (also needs `names`)
    bool kinds = true;          // Mesh::kind and Mesh::topology
    bool body_kind = true;      // Mesh::kind (also needs `kinds`)
    bool points = true;         // point-cloud meshes (false: they are left out on both sides)
    bool alpha = true;          // the alpha channel of colours
    bool line_colors = true;    // Polyline::color (also needs `mesh_color`)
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
// triangle_color of every triangle, in one pass over the groups (triangle_color alone scans them per call).
// With vertex_fallback = false, only the group or the mesh colour (the colour of the face, not of its corners).
std::vector<cadcore::Color> triangle_colors(const cadcore::Mesh& mesh, bool vertex_fallback = true);


// What a target format can hold, and the comparison that follows from it: the one source of the
// expectations of encode -> decode checks (the tests, `cadcli convert --verify`). Attributes a format
// cannot hold are the ones its encoder reports as losses; everything else must come back equal.
struct Capability {
    bool colors = true, tree = true, names = true, normals = true, properties = true, polylines = true;
    bool groups = true;  // face-group boundaries (runs of faces of one colour)
    bool unit = true;    // Scene::unit_to_mm
    bool color_exact = true;  // every colour (all four channels, 8 bits each) comes back as written
    bool points = true;       // point clouds (meshes of topology Points)
    bool point_normals = true;  // normals of point clouds
    bool unreferenced = true; // meshes and polylines no node refers to (false: a reader instantiates geometry through nodes only)
    bool vertex_colors = true; // per-vertex colours (false: a triangle has one colour)
    bool per_mesh = true;     // meshes keep their own normals / vertex colours (false: one vertex list for the file)
    bool face_order = true;   // triangles come back in their order with their first corner (false: in an order of the format's own)
    bool face_colors = true;  // face colours (groups, mesh colour) as such (false: stored as the colours of the triangles' corners)
    bool unreferenced_vertices = true;  // vertices no triangle uses are stored (false: only what triangles use)
    int position_bits = 0;    // positions quantized to this many bits over their bounding box (0 = float32 as they are)
    int normal_bits = 0;      // normals quantized to octahedral coordinates of this many bits (0 = float32 as they are)
    bool normal_exact = true; // normals come back as written (false: in a quantized code of the format's own, e.g. CGR's)
    bool mesh_names = true;   // mesh names come back (false: a reader names meshes after where it found them; node names kept)
    bool mesh_color = true;   // Mesh::color comes back as written (false: as the colour of the mesh's first face)
    double position = 0;  // absolute tolerance of coordinates (0 = exact float32)
    double transform = 0; // absolute tolerance of node matrix entries (0 = exact)
};

// By encoder id and variant id ("ply", "binary-le"), longest matching table key wins; strict for unknown ids.
Capability capability_of(std::string_view encoder, std::string_view variant);

// Comparison of decode(encode(x)) with x for a format of this capability, with no exemptions: everything is compared
// (corner by corner in triangle order, so encoders may re-index but not reorder). What an encoder reports as lost is
// applied to x first (tests/support/loss_model.hpp). Compare flatten(x) with flatten(decoded) when !capability.tree
// (world-space triangles).
CompareOptions options_for(const Capability& capability);

// The Loss::feature keys an encoder may report for what the format does not hold. "body-kind"
// (solid/surface) is a CATIA notion no mesh format stores; "topology": a mesh without triangles is
// read back as a point cloud.
std::vector<std::string> allowed_losses(const Capability& capability);

// The scene with the numbering a reader of a tree format gives: nodes reachable from the root renumbered in depth-first
// preorder (unreachable ones dropped), meshes and polylines in the order the nodes first use them (unused ones after, in
// their order). Nothing else changes; a tree format that numbers its objects by use is compared in this form.
Scene renumbered(const Scene& scene);

// The scene's triangles in world space as one mesh and its points as another (a mirrored instance keeps its
// winding reversed, as in world_triangles), instances expanded: the form in which scenes with different node
// trees are compared. Normals follow the transform, vertex colours are kept; meshes without normals or colours
// get 0 0 0 and their mesh colour where others have them. Groups are runs of the face colour.
// With unreferenced_as_points, the vertices no triangle uses (of a triangle mesh) count as points too: formats with one
// vertex list tell them from point clouds no better than a reader does.
Scene flatten(const Scene& scene, bool unreferenced_as_points = false);

}  // namespace cadcore::compare
