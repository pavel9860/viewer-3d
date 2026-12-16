// The web viewer's display file (KINS v2, kins2.hpp) from a decoded Scene: the world triangles of every mesh instance as one part
// (positions f32, one face id per source face group, or per instance without groups), one instance at the identity, and a "TREE"
// section holding JSON: {"format", "unit_to_mm", "warnings", "nodes": {name, inst, kids, props?: [[key, value]]},
// "instances": [{name, tri: [first, count], face: [first, count]}]}: the one tree layout of the viewer, also written by the STEP
// side (kernel/step/src/assembly.rs tree_json) and normalised on the page by kernel/web/scene.js. Throws std::runtime_error when the node tree is deeper than 512.
// File normals (Mesh::normals / triangle_normals) are carried into the file as its per-vertex octahedral normals (KINS2.md) when any mesh has
// them; texture coordinates (Mesh::uvs) have no place in KINS v2 and stay in the Scene.
#pragma once

#include <cstdint>
#include <string>
#include <vector>

#include "cadcore/scene.hpp"

namespace cadcore {

struct ViewMesh {
    std::vector<std::uint8_t> bytes;
    std::size_t triangles = 0, instances = 0, warnings = 0;
};

ViewMesh view_mesh(Scene scene);

// The pieces of a display file whose parts come from two sources: the baked triangles of the parts the scene stores (a part at the
// identity) and the parts waiting for the meshing of their exact B-rep (Scene::brep_parts), which the page meshes with kernel/cgmir and
// writes together (cgmir::view::merge). The tree is view_mesh's, with tokens where the merge puts numbers: `@T{k}@ @N{k}@ @F{k}@
// @M{k}@` the first triangle, triangle count, first face and face count of B-rep part k, and `@WARN@` / `@WARN0@` at the end of the
// warnings (the loss warnings of the B-rep parts that fail to mesh; `@WARN0@` when no other warning precedes).
struct ViewParts {
    std::vector<float> pos;
    std::vector<std::uint32_t> tri, face;
    std::vector<float> nrm;      // unit normal per triangle corner (9 per triangle) when a mesh has file normals, else empty; view_mesh writes them (the merge through kernel/cgmir takes none yet)
    std::uint32_t faces = 0;
    std::string tree;
    struct Placed { std::size_t brep; Matrix4 world; std::string warning; };
    std::vector<Placed> breps;   // in the order of the tokens' k
    std::size_t instances = 0, warnings = 0;
};

ViewParts view_parts(Scene scene);

}  // namespace cadcore
