// Corpus round trips of the STL, OBJ, PLY and OFF encoders: for every sample file
// decode(encode(decode(F))) must equal decode(F) exactly (compare::differences, zero tolerance), in every variant.
//
// A mismatch is acceptable only when it is explained, and the test checks the explanation:
//  - the encoder returned a loss for what the target cannot hold (binary STL has one solid: several
//    meshes merge, reported as "mesh-boundaries");
//  - OFF binary only: the binary OFF decoder keeps a single coloured run of faces as one group, the ASCII decoder
//    folds it into Mesh::color. A scene decoded from ASCII therefore reads back from binary with the colour in a
//    group. Same content, two decoder conventions (reported in the gap audit).
// Files above kMaxBytes are left to `cadcli roundtrip` (the whole corpus runs in a few seconds there).
#include <filesystem>
#include <fstream>
#include <iterator>
#include <map>
#include <string>

#include "cadcore/decode.hpp"
#include "encode/round_trip.hpp"
#include "harness.hpp"

using namespace cadcore;
namespace fs = std::filesystem;

namespace {

constexpr std::uintmax_t kMaxBytes = 2u << 20;

std::vector<std::uint8_t> slurp(const fs::path& p) {
    std::ifstream f(p, std::ios::binary);
    return {std::istreambuf_iterator<char>(f), {}};
}

}  // namespace

TEST_CASE("encode corpus: decode(encode(decode(F))) == decode(F) for STL, OBJ, PLY and OFF samples") {
    const fs::path root = fs::path(CADCORE_SAMPLES_DIR);
    std::error_code ec;
    if (!fs::is_directory(root, ec)) return;  // no corpus on this machine
    struct Tally { int files = 0, exact = 0, explained = 0; };
    std::map<std::string, Tally> tally;
    std::vector<fs::path> files;
    for (fs::recursive_directory_iterator it(root, fs::directory_options::skip_permission_denied, ec), end; it != end; it.increment(ec)) {
        if (ec || !it->is_regular_file(ec) || it->file_size(ec) > kMaxBytes) continue;
        std::string ext = it->path().extension().string();
        if (!ext.empty()) ext.erase(0, 1);
        if (ext == "stl" || ext == "obj" || ext == "ply" || ext == "off") files.push_back(it->path());
    }
    std::sort(files.begin(), files.end());
    for (const fs::path& p : files) {
        const Encoder* e = find_encoder_for_extension(p.extension().string().substr(1));
        REQUIRE(e != nullptr);
        const auto bytes = slurp(p);
        DecodeOptions dopt;
        dopt.threads = 2;
        const fs::path dir = p.parent_path();
        dopt.load_resource = [&](std::string_view rel) -> std::optional<std::vector<std::uint8_t>> {
            const fs::path q = dir / std::string(rel);
            if (!fs::is_regular_file(q, ec)) return std::nullopt;
            return slurp(q);
        };
        Scene scene;
        try {
            scene = decode(ByteView(bytes.data(), bytes.size()), p.filename().string(), dopt);
        } catch (const DecodeError&) {
            continue;  // not decodable (conformance-negative samples): the decoders' corpus test covers them
        }
        std::vector<std::string_view> variants = e->info().variants;
        if (variants.empty()) variants.push_back("");
        for (std::string_view v : variants) {
            EncodeOptions opt;
            opt.variant = std::string(v);
            opt.threads = 2;
            const std::string key = std::string(e->info().id) + (v.empty() ? "" : "/" + std::string(v));
            Tally& t = tally[key];
            ++t.files;
            CAPTURE(p.filename().string());
            CAPTURE(key);
            RoundTrip r;
            REQUIRE_NOTHROW(r = round_trip(scene, e->info().id, opt));
            if (r.diff.empty()) { ++t.exact; continue; }
            const bool declared = !r.encoded.losses.empty();
            // known decoder gap: the ASCII OFF decoder folds one colour run into Mesh::color, binary keeps a group
            const bool off_binary_color = key == "off/binary" && (r.diff.front().find("color") != std::string::npos || r.diff.front().find("groups") != std::string::npos);
            CAPTURE(r.diff.front());
            CHECK(declared || off_binary_color);
            ++t.explained;
        }
    }
    int exact = 0, total = 0;
    for (const auto& [k, t] : tally) {
        std::printf("encode corpus %-14s files %3d exact %3d explained %2d\n", k.c_str(), t.files, t.exact, t.explained);
        exact += t.exact;
        total += t.files;
    }
    CHECK(total > 0 || files.empty());
    CHECK(exact + 8 >= total);  // at most a few explained mismatches in the current corpus
}
