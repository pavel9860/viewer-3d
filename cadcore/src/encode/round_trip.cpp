#include "encode/round_trip.hpp"

#include <optional>

#include "cadcore/decode.hpp"
#include "encode/common.hpp"

namespace cadcore {

RoundTrip round_trip(const Scene& scene, std::string_view encoder_id, const EncodeOptions& options, const compare::CompareOptions& compare) {
    const Encoder* e = find_encoder(encoder_id);
    if (!e) enc::fail(EncodeErrorCode::UnknownFormat, "no encoder '" + std::string(encoder_id) + "'");
    RoundTrip r;
    r.encoded = e->encode(scene, options);
    DecodeOptions d;
    d.threads = options.threads;
    d.load_resource = [&](std::string_view path) -> std::optional<std::vector<std::uint8_t>> {
        for (const OutputFile& f : r.encoded.files)
            if (f.path == path) return std::vector<std::uint8_t>(f.bytes.begin(), f.bytes.end());
        return std::nullopt;
    };
    const OutputFile& main = r.encoded.files.front();
    r.decoded = decode(ByteView(main.bytes.data(), main.bytes.size()), main.path, d);
    for (const compare::Difference& diff : compare::differences(scene, r.decoded, compare)) r.diff.push_back(compare::to_string(diff));
    return r;
}

}  // namespace cadcore
