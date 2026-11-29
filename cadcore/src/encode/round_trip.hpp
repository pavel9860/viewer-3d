// Internal (not public API): decode(encode(scene)) in memory, compared with the scene.
#pragma once

#include <string>
#include <string_view>
#include <vector>

#include "cadcore/encode.hpp"
#include "core/scene_compare.hpp"

namespace cadcore {

struct RoundTrip {
    EncodeResult encoded;
    Scene decoded;                      // the files of `encoded` decoded again (side files resolved from `encoded`)
    std::vector<std::string> diff;      // compare::differences(scene, decoded); empty = the round trip is exact
};

// The comparison of an exact round trip: every stored value equal; Scene::warnings and notes are not compared
// (the decoder of an encoder's output may note other things than the source decoder).
inline compare::CompareOptions exact_round_trip() {
    compare::CompareOptions o;
    o.warnings = compare::MessageRule::Ignore;
    return o;
}

// Encodes `scene` with the encoder `encoder_id`, decodes the main file (its side files come from the encode
// result) and compares. Throws EncodeError or DecodeError.
RoundTrip round_trip(const Scene& scene, std::string_view encoder_id, const EncodeOptions& options = {}, const compare::CompareOptions& compare = exact_round_trip());

}  // namespace cadcore
