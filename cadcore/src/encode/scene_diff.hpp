// Internal (not public API): exact comparison of two scenes, for the encoders' own round-trip tests: decode(encode(S)) against S.
#pragma once

#include <cstddef>
#include <string>
#include <vector>

#include "cadcore/scene.hpp"

namespace cadcore {

struct SceneDiffOptions {
    // 0 = floats must be bit-identical (so -0 differs from 0, and equal NaN payloads match);
    // otherwise the absolute difference of every coordinate / normal / transform entry.
    double tolerance = 0;
    bool names = true;            // compare mesh and node names
    bool nodes = true;            // compare the node tree (names, transforms, references, properties)
    // Compare triangles by their corner values in order (position, normal, colour per corner) instead of the
    // vertex and index arrays: two meshes that differ only in vertex sharing and vertex order are equal.
    bool expand_vertices = false;
    bool normals = true;
    bool groups = true;
    bool messages = false;        // compare Scene::warnings and Scene::notes
};

// Differences, one line each, at most `limit` lines (then a final "... more"); empty = equal.
// Scene::format is never compared (it names the decoder, not the content).
std::vector<std::string> diff_scenes(const Scene& a, const Scene& b, const SceneDiffOptions& options = {}, std::size_t limit = 20);

}  // namespace cadcore
