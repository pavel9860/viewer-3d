// The only place that knows the encoder API (include/cadcore/encode.hpp). Compiled when that header
// exists (CADCORE_HAS_ENCODE); everything else in the test kit is independent of it.
//
// Assumed API shape (agent 2's design; adapt encode_adapter.cpp when it differs):
//   struct EncodeOptions { std::string variant; unsigned threads = 0; };
//   struct EncodedFile   { std::string name; std::vector<std::uint8_t> bytes; };
//   struct EncodeResult  { std::vector<EncodedFile> files; std::vector<std::string> losses; };
//   struct EncoderInfo   { std::string_view id, description; std::vector<std::string_view> extensions;
//                          std::vector<VariantInfo> variants; };   // VariantInfo { std::string_view id, description; }
//   class Encoder { const EncoderInfo& info() const; EncodeResult encode(const Scene&, const EncodeOptions&) const; };
//   const std::vector<const Encoder*>& encoders();  const Encoder* find_encoder(std::string_view id);
#pragma once

#ifdef CADCORE_HAS_ENCODE

#include <string>
#include <vector>

#include "support/roundtrip.hpp"

namespace testsupport::rt {

// What a format holds: the attributes decode(encode(x)) must give back. Everything not listed as
// lost is compared; a relaxation here is a recorded, reviewed loss of that format.
struct Capability {
    bool colors = true, tree = true, names = true, normals = true, properties = true, polylines = true;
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
