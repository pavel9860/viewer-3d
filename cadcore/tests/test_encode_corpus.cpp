// Corpus round trips of the STL, OBJ, PLY and OFF encoders: for every sample file
// decode(encode(decode(F))) must equal decode(F) exactly (compare::differences, zero tolerance), in every variant.
//
// A mismatch is acceptable only when it is explained, and the test checks the explanation: the encoder reported a
// loss for what the target cannot hold (binary STL has one solid: several meshes merge, "mesh-boundaries"), and the
// scenes are equal in everything it did not report (compare::options_for, as the corpus round trip tool compares).
// Files above kMaxBytes are left to `cadcli roundtrip` (the whole corpus runs in a few seconds there).
#include <filesystem>
#include <fstream>
#include <iterator>
#include <algorithm>
#include <charconv>
#include <map>
#include <set>
#include <string>

#include "cadcore/decode.hpp"
#include "cadcore/encode.hpp"
#include "codec/xml.hpp"
#include "core/scene_compare.hpp"
#include "formats/zip.hpp"
#include "encode/round_trip.hpp"
#include "harness.hpp"
#include "support/loss_model.hpp"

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
        if (it->is_directory(ec) && it->path().filename() == "_redundant") { it.disable_recursion_pending(); continue; }  // samples/_redundant: files moved by tools/sample_prune.py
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
            // explained: the source with the reported losses applied equals the decode, with no exemption left (as the corpus tool)
            std::vector<std::string> features;
            for (const Loss& l : r.encoded.losses) features.push_back(l.feature);
            CAPTURE(r.diff.front());
            CHECK(!features.empty());
            const compare::Capability cap = compare::capability_of(e->info().id, v);
            const bool topology = std::find(features.begin(), features.end(), "topology") != features.end();
            std::string problem;
            const Scene want = testsupport::rt::apply_losses(scene, std::string(e->info().id), std::string(v), features, problem);
            CAPTURE(problem);
            CHECK(problem.empty());
            const auto diffs = compare::differences(compare::flatten(want, topology), compare::flatten(r.decoded, topology), compare::options_for(cap));
            CHECK(diffs.empty());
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

namespace {

// The product structure of a 3DXML archive, order free: per element kind the sorted names, and the sorted Instance3D
// matrices (12 doubles each); the formats of the ReferenceReps.
struct Structure {
    std::map<std::string, std::vector<std::string>> names;
    std::vector<std::vector<double>> matrices;
    std::set<std::string> formats;
};

template <class V> Structure structure_of(const V& bytes) {
    Structure out;
    formats::ZipArchive zip(ByteView(bytes.data(), bytes.size()));
    const auto manifest = zip.read("Manifest.xml");
    REQUIRE(manifest);
    xml::Document md(ByteView(manifest->data(), manifest->size()));
    const auto root = zip.read(std::string(md.root().child("Root")->text));
    REQUIRE(root);
    xml::Document d(ByteView(root->data(), root->size()));
    const xml::Element* ps = d.root().child("ProductStructure");
    REQUIRE(ps);
    for (const xml::Element* e : ps->children) {
        const std::string kind(e->local());
        if (kind != "InstanceRep") out.names[kind].push_back(std::string(e->attr("name")));
        else out.names[kind].push_back({});  // the decoder does not read InstanceRep names: counted only
        if (kind == "ReferenceRep") out.formats.insert(std::string(e->attr("format")));
        if (kind == "Instance3D") {
            std::vector<double> m;
            const std::string_view t = e->child("RelativeMatrix")->text;
            for (std::size_t i = 0; i < t.size();) {
                while (i < t.size() && (t[i] == ' ' || t[i] == '\t' || t[i] == '\n')) ++i;
                if (i == t.size()) break;
                double v = 0;
                const auto r = std::from_chars(t.data() + i, t.data() + t.size(), v);
                REQUIRE(r.ec == std::errc());
                m.push_back(v);
                i = std::size_t(r.ptr - t.data());
            }
            out.matrices.push_back(std::move(m));
        }
    }
    for (auto& [k, v] : out.names) std::sort(v.begin(), v.end());
    std::sort(out.matrices.begin(), out.matrices.end());
    return out;
}

}  // namespace

TEST_CASE("encode corpus: 3DXML samples re-encode (both variants) to the same product structure, and decode(encode(decode(F))) is decode(F) with only the reported losses") {
    const fs::path root = fs::path(CADCORE_SAMPLES_DIR);
    std::error_code ec;
    if (!fs::is_directory(root, ec)) return;  // no corpus on this machine
    std::vector<fs::path> files;
    for (fs::recursive_directory_iterator it(root, fs::directory_options::skip_permission_denied, ec), end; it != end; it.increment(ec)) {
        if (it->is_directory(ec) && it->path().filename() == "_redundant") { it.disable_recursion_pending(); continue; }  // samples/_redundant: files moved by tools/sample_prune.py
        if (ec || !it->is_regular_file(ec)) continue;
        std::string ext = it->path().extension().string();
        std::transform(ext.begin(), ext.end(), ext.begin(), [](unsigned char c) { return char(std::tolower(c)); });
        if (ext == ".3dxml") files.push_back(it->path());
    }
    std::sort(files.begin(), files.end());
    int tested = 0, tessellated = 0;
    for (std::size_t k = 0; k < files.size(); ++k) {
        const fs::path& p = files[k];
        CAPTURE(k);  // the index in the sorted list (sample names stay out of the output)
        const auto bytes = slurp(p);
        DecodeOptions dopt;
        dopt.threads = 2;
        Scene scene;
        try {
            scene = decode(ByteView(bytes.data(), bytes.size()), "sample.3dxml", dopt);
        } catch (const DecodeError&) {
            continue;  // not decodable: the decoder's corpus tests cover it
        }
        ++tested;
        for (const char* variant : {"xml", "uvr"}) {  // both forms of representation
            CAPTURE(variant);
            EncodeOptions opt;
            opt.threads = 2;
            opt.variant = variant;
            RoundTrip r;
            REQUIRE_NOTHROW(r = round_trip(scene, "3dxml", opt));
            std::vector<std::string> features;
            for (const Loss& l : r.encoded.losses) features.push_back(l.feature);
            CAPTURE(features.size());
            // The decoder's product structure is written back as it was: no structural loss.
            for (const char* f : {"root-node", "reference-nodes", "shared-nodes", "mesh-instancing", "node-matrix", "name-encoding"})
                CHECK(std::find(features.begin(), features.end(), f) == features.end());
            std::string problem;
            const Scene want = testsupport::rt::apply_losses(scene, "3dxml", variant, features, problem);
            CAPTURE(problem);
            CHECK(problem.empty());
            const auto diffs = compare::differences(compare::renumbered(want), compare::renumbered(r.decoded), compare::options_for(compare::capability_of("3dxml", variant)));
            CHECK(diffs.empty());
            // Re-encode comparison: the same Reference3D, Instance3D, ReferenceRep and InstanceRep elements (names, matrices).
            const Structure a = structure_of(bytes), b = structure_of(r.encoded.files.at(0).bytes);
            CHECK(a.names == b.names);
            CHECK(a.matrices == b.matrices);
            if (a.formats == std::set<std::string>{"TESSELLATED"} && std::string(variant) == "xml") {
                ++tessellated;  // XML representations: mesh names (their files) come back too
                CHECK(std::find(features.begin(), features.end(), "mesh-file-names") == features.end());
            }
        }
    }
    std::printf("encode corpus 3dxml: %d decodable samples, %d with XML-tessellated representations\n", tested, tessellated);
    CHECK(tested > 0 || files.empty());
}
