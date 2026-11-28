// The only place that knows the encoder API (include/cadcore/encode.hpp). Compiled when that header
// exists (CADCORE_HAS_ENCODE); everything else in the test kit is independent of it.
//
// Encoder API: include/cadcore/encode.hpp (Encoder::info().variants are strings, "" = default; an
// OutputFile has `path` and `bytes`; losses are {feature, detail}; EncodeOptions carries variant, threads).
#pragma once

#ifdef CADCORE_HAS_ENCODE

#include <string>
#include <vector>

#include "support/roundtrip.hpp"

namespace testsupport::rt {

// What a format holds: the attributes decode(encode(x)) must give back. Everything not listed as
// lost is compared; a relaxation here is a recorded, reviewed loss of that format.
struct Capability {
    bool colors = true, tree = true, names = true, normals = true, properties = true, polylines = true, groups = true, unit = true;  // groups: face-group boundaries (colour runs); unit: unit_to_mm
    double position = 0;  // absolute tolerance (0 = exact float32)
};
// Table lookup by encoder id and variant id (prefix match, longest first); strict defaults for unknown ids.
Capability capability_of(const std::string& encoder, const std::string& variant);

// One Pair per (encoder, variant), expectations from capability_of. Geometry is compared in world
// space as coloured triangle sets (encoders may re-index); the tree, names, normals, ... only for
// formats that hold them.
std::vector<Pair> encoder_pairs();

}  // namespace testsupport::rt

#endif
