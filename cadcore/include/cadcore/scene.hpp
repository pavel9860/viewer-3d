// The format-independent result of decoding: meshes, edges, an instance tree.
#pragma once

#include <array>
#include <cstdint>
#include <string>
#include <utility>
#include <vector>

namespace cadcore {

struct Color {
    std::uint8_t r = 200, g = 200, b = 200, a = 255;
    bool operator==(const Color&) const = default;
};

enum class BodyKind : std::uint8_t { Unknown, Solid, Surface };

// Triangles: `indices` holds 3 entries per triangle. Points: a point cloud, `indices` is empty
// and every vertex is one point.
enum class Topology : std::uint8_t { Triangles, Points };

// Triangle range [first, first + count) that came from one source face / group.
struct FaceGroup {
    std::uint32_t first = 0;
    std::uint32_t count = 0;
    Color color;
};

struct Mesh {
    std::string name;
    std::vector<float> positions;       // x, y, z per vertex
    // Normals are optional and bound in one of two ways (a mesh holds at most one of the two arrays):
    //  - normals: x, y, z per vertex, parallel to positions (smooth shading: OBJ, PLY, OFF, glTF, CATIA);
    //  - triangle_normals: x, y, z per triangle, 3 floats per 3 indices (one normal per facet: STL).
    // The normal of corner c of triangle t is the triangle's when triangle_normals is set, else its vertex's
    // (corner_normal). Point clouds have per-vertex normals only.
    std::vector<float> normals;
    std::vector<float> triangle_normals;
    // Texture coordinates (glTF TEXCOORD_0): u, v per vertex, parallel to positions, optional. Kept in the Scene only: the display
    // file (KINS v2) has no place for them and the viewer draws no textures.
    std::vector<float> uvs;
    std::vector<std::uint8_t> colors;   // optional per-vertex RGBA
    std::vector<std::uint32_t> indices; // 3 per triangle
    std::vector<FaceGroup> groups;      // optional per-face colours / picking ranges
    Color color;                        // default colour when no groups
    BodyKind kind = BodyKind::Unknown;
    Topology topology = Topology::Triangles;

    std::size_t vertex_count() const { return positions.size() / 3; }
    std::size_t triangle_count() const { return indices.size() / 3; }
    bool has_normals() const { return !normals.empty() || !triangle_normals.empty(); }
    // x, y, z of the normal of corner c (0..2) of triangle t; the mesh must have normals.
    const float* corner_normal(std::size_t t, std::size_t c) const {
        return triangle_normals.empty() ? &normals[std::size_t(indices[t * 3 + c]) * 3] : &triangle_normals[t * 3];
    }
};

struct Polyline {
    std::vector<float> points;  // x, y, z per point
    Color color{0, 0, 0, 255};
};

using Matrix4 = std::array<double, 16>;  // column-major, like glTF
constexpr Matrix4 kIdentity{1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1};

struct Node {
    std::string name;
    Matrix4 transform = kIdentity;          // relative to the parent
    std::vector<std::uint32_t> meshes;      // indices into Scene::meshes
    std::vector<std::uint32_t> polylines;   // indices into Scene::polylines
    std::vector<std::uint32_t> children;    // indices into Scene::nodes
    // Named non-geometric data of the node as decoded (e.g. a CATIA product's type and
    // application attributes such as a piping specification), in file order.
    std::vector<std::pair<std::string, std::string>> properties;
};

// A part with no stored tessellation whose exact B-rep was decoded (DecodeOptions::exact_brep): the CGM IR (cadcore/brep.hpp
// serialization), to be meshed by the caller (the viewer meshes it with kernel/cgmir) and given back through
// Scene::attach_brep_mesh. `node` is the node the triangles belong to (kNoNode: the scene's root, flat formats).
constexpr std::uint32_t kNoNode = 0xffffffffu;
struct BrepPart {
    std::uint32_t node = kNoNode;
    std::string warning;                // the loss warning this part causes while it is not meshed
    std::vector<std::uint8_t> ir;
};

// One object of a CATIA part's feature container (CATPrtCont), as the container stores it. Type is the object's class name,
// or "unknown <n>" for an object the reader does not decode (n = its object kind). Indices refer to PartFeatures::features.
struct FeatureParam {
    std::string name;    // attribute name (or "value" for a knowledgeware parameter)
    std::string type;    // attribute type name, "" when none
    std::string value;   // text: integers in decimal, reals in shortest round-trip form, names as written
    std::string unit;    // knowledgeware unit class (LENGTH, ANGLE, ...), "" for plain attributes
};
struct FeatureLink {
    std::string attr;                 // relation attribute (_FtrList is the containment list, see Feature::parent)
    std::vector<std::int32_t> to;     // features, in stored order
    std::string other;                // targets that are not an object of this container, as text; "" none
};
struct Feature {
    std::uint32_t id = 0;             // object id in the container (0: an unknown object without a header)
    std::uint8_t kind = 0;            // object kind byte (0, 2 parameter, 7; 3 and 8 unknown)
    std::string type, name;
    std::int32_t parent = -1;         // feature whose _FtrList holds this one, -1 none
    std::vector<std::int32_t> children;  // the _FtrList of this feature, in order
    std::vector<FeatureParam> params;
    std::vector<FeatureLink> links;
};
struct PartFeatures {
    std::uint32_t node = kNoNode;     // the node of the part (kNoNode: the scene's root)
    std::string container;            // "CATPrtCont"
    std::string release;              // saving release string of the container
    bool complete = true;             // false: only object classes and names were read (container not decoded in full)
    std::vector<Feature> features;    // in object order
};

struct Scene {
    std::string format;                 // decoder name, e.g. "stl-binary"
    std::vector<Mesh> meshes;
    std::vector<Polyline> polylines;
    std::vector<Node> nodes;            // nodes[0] is the root
    double unit_to_mm = 1.0;            // multiply coordinates by this to get millimetres
    std::vector<std::string> warnings;  // content that could not be shown (a loss): always user-visible
    std::vector<std::string> notes;     // informational, no geometry lost (e.g. unsupported material extension)
    std::vector<BrepPart> brep_parts;   // parts shown from their exact B-rep once meshed (see BrepPart)
    std::vector<PartFeatures> part_features;  // CATIA feature trees (read-only, no geometry)

    std::size_t triangle_count() const;
    std::size_t vertex_count() const;
    // Root node referencing every mesh/polyline, for flat formats.
    void make_flat_root(const std::string& name = "root");
    // The triangles of brep_parts[i]: positions (xyz), indices (3 per triangle) and the number of triangles of each face in
    // order (one FaceGroup per face). Adds a mesh to the part's node and drops the part's loss warning.
    void attach_brep_mesh(std::size_t i, std::vector<float> positions, std::vector<std::uint32_t> indices, const std::vector<std::uint32_t>& face_triangles);
};

}  // namespace cadcore
