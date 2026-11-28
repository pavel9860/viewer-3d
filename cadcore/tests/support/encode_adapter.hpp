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

// One Pair per (encoder, variant), expectations from capability_of. Geometry is compared in world
// space as coloured triangle sets (encoders may re-index); the tree, names, normals, ... only for
// formats that hold them.
std::vector<Pair> encoder_pairs();

}  // namespace testsupport::rt

#endif
