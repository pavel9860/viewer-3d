// Helpers shared by the test files: reading corpus/fixture files (absent samples SKIP the case,
// a failure under --require-samples), decoding written parts, tolerance compare.
#pragma once

#include <algorithm>
#include <cmath>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <map>
#include <optional>
#include <string>
#include <vector>

#include "cadcore/decode.hpp"
#include "harness.hpp"
#include "testgen/testgen.hpp"

namespace testsupport {

inline std::filesystem::path samples_dir() { return CADCORE_SAMPLES_DIR; }

// Path under the sample corpus; SKIPs the running case when it does not exist.
inline std::filesystem::path sample(const std::string& rel) {
    const std::filesystem::path p = samples_dir() / rel;
    if (!std::filesystem::exists(p)) SKIP("sample absent: " + rel);
    return p;
}

// Corpus files are named by neutral keys; the key -> path table is the untracked manifest
// samples/local_tests.tsv ("key<TAB>path relative to the samples folder", # comments). Expected values
// derived from the corpus files (assembly tables, outlines) live next to them and are listed there too.
// Nothing about the files (names, paths) is in the repository.
inline const std::map<std::string, std::string>& manifest() {
    static const std::map<std::string, std::string> m = [] {
        std::map<std::string, std::string> out;
        std::ifstream f(samples_dir() / "local_tests.tsv");
        for (std::string line; std::getline(f, line);) {
            const auto tab = line.find('\t');
            if (line.empty() || line[0] == '#' || tab == std::string::npos) continue;
            out[line.substr(0, tab)] = line.substr(tab + 1);
        }
        return out;
    }();
    return m;
}

// The path a manifest key names; SKIPs the running case when the manifest, the key or the file is missing.
inline std::filesystem::path local(const std::string& key) {
    const auto it = manifest().find(key);
    if (it == manifest().end()) SKIP("no entry '" + key + "' in samples/local_tests.tsv");
    const std::filesystem::path p = samples_dir() / it->second;
    if (!std::filesystem::exists(p)) SKIP("the file of '" + key + "' is absent");
    return p;
}

// The text of a manifest entry's file (expected values), without trailing newlines.
inline std::string local_text(const std::string& key) {
    std::ifstream f(local(key));
    std::string s((std::istreambuf_iterator<char>(f)), std::istreambuf_iterator<char>());
    while (!s.empty() && s.back() == '\n') s.pop_back();
    return s;
}

// The bytes of a file; SKIPs the running case when it does not exist.
inline std::vector<std::uint8_t> read_file(const std::filesystem::path& p) {
    std::ifstream f(p, std::ios::binary);
    if (!f) SKIP("file absent: " + p.filename().string());
    return std::vector<std::uint8_t>((std::istreambuf_iterator<char>(f)), std::istreambuf_iterator<char>());
}

// Decodes the first file of a written part; the other files resolve as resources.
// threads = 0 leaves DecodeOptions::threads at its default (which honours CADCORE_THREADS); a non-zero
// count is capped by CADCORE_THREADS, so capped (sanitizer, CI) runs stay capped.
inline unsigned capped_threads(unsigned n) {
    const char* e = std::getenv("CADCORE_THREADS");
    const unsigned cap = e ? unsigned(std::atoi(e)) : 0;
    return cap && n > cap ? cap : n;
}

inline cadcore::Scene decode_files(const cadcore::testgen::Files& files, unsigned threads = 0) {
    cadcore::DecodeOptions opt;
    if (threads) opt.threads = capped_threads(threads);
    opt.load_resource = [&](std::string_view path) -> std::optional<std::vector<std::uint8_t>> {
        for (const auto& [name, bytes] : files)
            if (name == path) return bytes;
        return std::nullopt;
    };
    const auto& main = files.front();
    return cadcore::decode(cadcore::ByteView(main.second.data(), main.second.size()), main.first, opt);
}

// |a - b| within rel * max(1, |b|).
inline bool near(double a, double b, double rel) { return std::fabs(a - b) <= rel * std::max(1.0, std::fabs(b)); }

}  // namespace testsupport
