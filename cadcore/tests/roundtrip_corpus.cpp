// Corpus round trip: every decodable file of the given directories is decoded, encoded by every
// encoder variant, decoded again and compared (support/roundtrip.hpp). Built with the encoder API.
//
//   cadcore_roundtrip DIR... [--encoder ID] [--limit N] [--max-bytes N] [--full] [--jobs N]
//
// --full also runs the repeat / threads / stable stages (default: preserved only, much faster).
// Exit status 1 when any pair fails; the first difference of every failure is printed.
#ifdef CADCORE_HAS_ENCODE

#include <algorithm>
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <filesystem>
#include <map>
#include <mutex>
#include <set>
#include <string>
#include <thread>

#include "assembly_gt.hpp"
#include "cadcore/decode.hpp"
#include "support/encode_adapter.hpp"
#include "support/fixtures.hpp"

namespace fs = std::filesystem;
using namespace testsupport::rt;

int main(int argc, char** argv) {
    std::vector<fs::path> dirs;
    std::string only;
    std::size_t limit = SIZE_MAX, max_bytes = 64u << 20;
    int jobs = 2;
    bool full = false;
    for (int i = 1; i < argc; ++i) {
        const std::string a = argv[i];
        if (a == "--encoder" && i + 1 < argc) only = argv[++i];
        else if (a == "--limit" && i + 1 < argc) limit = std::size_t(std::atoll(argv[++i]));
        else if (a == "--max-bytes" && i + 1 < argc) max_bytes = std::size_t(std::atoll(argv[++i]));
        else if (a == "--jobs" && i + 1 < argc) jobs = std::min(4, std::max(1, std::atoi(argv[++i])));
        else if (a == "--full") full = true;
        else dirs.push_back(a);
    }
    std::set<std::string> exts;
    for (const cadcore::Decoder* d : cadcore::decoders())
        for (auto e : d->info().extensions) exts.insert(std::string(e));
    std::vector<fs::path> files;
    for (const fs::path& d : dirs)
        for (auto it = fs::recursive_directory_iterator(d, fs::directory_options::skip_permission_denied); it != fs::recursive_directory_iterator(); ++it) {
            if (!it->is_regular_file() || it->file_size() > max_bytes) continue;
            std::string e = it->path().extension().string();
            if (e.size() < 2) continue;
            e = e.substr(1);
            std::transform(e.begin(), e.end(), e.begin(), ::tolower);
            if (exts.count(e)) files.push_back(it->path());
        }
    std::sort(files.begin(), files.end());
    if (files.size() > limit) files.resize(limit);
    std::vector<Pair> pairs = encoder_pairs();
    pairs.erase(std::remove_if(pairs.begin(), pairs.end(), [&](const Pair& p) { return !only.empty() && p.name.rfind(only, 0) != 0; }), pairs.end());
    for (Pair& p : pairs) p.check_stable = p.check_repeat = p.check_threads = full;

    struct Tally { std::size_t ok = 0, failed = 0; };
    std::map<std::string, Tally> by_pair;
    std::mutex m;
    std::atomic<std::size_t> next{0}, undecodable{0};
    auto worker = [&] {
        for (std::size_t i; (i = next++) < files.size();) {
            const fs::path& f = files[i];
            cadcore::Scene scene;
            try {
                const auto bytes = gt::read_file(f);
                scene = cadcore::decode(cadcore::ByteView(bytes.data(), bytes.size()), f.filename().string(), gt::folder_options(f.parent_path()));
            } catch (const std::exception&) {
                ++undecodable;  // the corpus command's business, not a round-trip failure
                continue;
            }
            if (scene.meshes.empty()) continue;
            for (const Pair& p : pairs) {
                const Outcome o = run_pair(p, scene, 1);
                const std::lock_guard<std::mutex> lock(m);
                (o.ok() ? by_pair[p.name].ok : by_pair[p.name].failed)++;
                if (!o.ok()) std::printf("FAIL %-18s %s: %s\n", p.name.c_str(), f.filename().string().c_str(), o.describe().c_str());
            }
        }
    };
    std::vector<std::thread> pool;
    for (int j = 1; j < jobs; ++j) pool.emplace_back(worker);
    worker();
    for (auto& t : pool) t.join();
    std::size_t failed = 0;
    std::printf("\n%-20s %8s %8s\n", "encoder/variant", "ok", "failed");
    for (const auto& [name, t] : by_pair) {
        std::printf("%-20s %8zu %8zu\n", name.c_str(), t.ok, t.failed);
        failed += t.failed;
    }
    std::printf("%zu files, %zu not decodable (skipped), %zu failures\n", files.size(), undecodable.load(), failed);
    return failed ? 1 : 0;
}

#else
int main() { return 0; }
#endif
