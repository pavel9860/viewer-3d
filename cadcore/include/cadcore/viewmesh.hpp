// The web viewer's display file (KINS v2, kins2.hpp) from a decoded Scene: the world triangles of every mesh instance as one part
// (positions f32, one face id per source face group, or per instance without groups), one instance at the identity, and a "TREE"
// section holding JSON: {"format", "unit_to_mm", "warnings", "nodes": {name, inst, kids, props?: [[key, value]]},
// "instances": [{name, tri: [first, count], face: [first, count]}]}: the one tree layout of the viewer, also written by the STEP
// side (kernel/step/src/assembly.rs tree_json) and normalised on the page by kernel/web/scene.js. Throws std::runtime_error when the node tree is deeper than 512.
#pragma once

#include <cstdint>
#include <vector>

#include "cadcore/scene.hpp"

namespace cadcore {

struct ViewMesh {
    std::vector<std::uint8_t> bytes;
    std::size_t triangles = 0, instances = 0, warnings = 0;
};

ViewMesh view_mesh(Scene scene);

}  // namespace cadcore
