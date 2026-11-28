// Internal (not public API): decode(encode(scene)) in memory, compared with the scene.
#pragma once

#include <string>
#include <string_view>
#include <vector>

#include "cadcore/encode.hpp"
#include "encode/scene_diff.hpp"

namespace cadcore {

struct RoundTrip {
    EncodeResult encoded;
    Scene decoded;                      // the files of `encoded` decoded again (side files resolved from `encoded`)
    std::vector<std::string> diff;      // diff_scenes(scene, decoded); empty = the round trip is exact
};

// Encodes `scene` with the encoder `encoder_id`, decodes the main file (its side files come from the encode
// result) and compares. Throws EncodeError or DecodeError.
RoundTrip round_trip(const Scene& scene, std::string_view encoder_id, const EncodeOptions& options = {}, const SceneDiffOptions& compare = {});

}  // namespace cadcore
