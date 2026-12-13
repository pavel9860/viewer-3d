// Corpus round trip: every file of the given directories that a decoder reads is decoded, encoded by every
// encoder variant, decoded again and compared (support/roundtrip.hpp). Built with the encoder API.
//
//   cadcore_roundtrip DIR... [--encoder ID] [--only NAME] [--max-bytes N] [--max-triangles N] [--full] [--huge] [--jobs N]
//                     [--profile] [--verbose]
//
// Every file is accounted for: it is undecodable (the corpus command's business, listed with the reason),
// decodes to no geometry, or is tested; each variant's ok + failed equals the number tested. Files over
// --max-bytes (default 256 KiB) or scenes over --max-triangles (default 30000) are listed per format as not run (the
// default run takes seconds); --full raises both limits to 1 MB and 60k triangles and also runs the repeat / threads / stable stages. Failures are grouped by cause (stage and first difference with the --huge lifts the limits entirely (minutes, GBs).
// numbers removed). --profile prints where the time went. Exit status 1 when any pair fails.
#ifdef CADCORE_HAS_ENCODE

#include <functional>
#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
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

namespace {

enum class Fate { Untested, Undecodable, NoGeometry, Tested };

struct Row {
    fs::path path;
    std::uintmax_t bytes = 0;
    Fate fate = Fate::Untested;
    std::string format;   // decoder name of the scene, or the extension when it did not decode
    std::string reason;   // undecodable: the error; no geometry: the warnings' first line
    double decode_ms = 0;
    std::vector<Outcome> outcomes;   // one per pair
};

// Digits and colours removed: "meshes[3].triangles[colour #0000ffff]: ..." -> "meshes[#].triangles[colour]".
std::string cause_of(const Outcome& o) {
    std::string s = o.stage;
    if (o.stage == "losses") {  // "undeclared loss reported: <feature>: <detail>" or a problem of the loss model
        const std::string key = "undeclared loss reported: ";
        if (o.error.rfind(key, 0) == 0) return s + ": " + o.error.substr(key.size(), o.error.find(':', key.size()) - key.size());
        std::string text;
        for (char ch : o.error) text += ch == '\'' ? '\'' : ch;
        return s + ": " + text.substr(0, text.find('\'', text.find('\'') + 1) + 1);
    }
    std::string what = o.diffs.empty() ? o.error : o.diffs.front().path;
    if (const auto c = what.find("[colour"); c != std::string::npos) what.erase(c + 7, what.find(']', c) - c - 7);
    std::string out;
    for (char ch : what) {
        if (ch >= '0' && ch <= '9') { if (out.empty() || out.back() != '#') out += '#'; }
        else out += ch;
    }
    return s + ": " + out;
}

double ms_since(std::chrono::steady_clock::time_point t) { return std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t).count(); }

// Size of the scene as the encoders see it: triangles + vertices + polyline points with every instance baked (a mesh placed
// 30,000 times counts 30,000 times).
std::uint64_t placed_triangles(const cadcore::Scene& scene) {
    std::vector<std::uint64_t> memo(scene.nodes.size(), UINT64_MAX);
    std::vector<bool> open(scene.nodes.size(), false);
    std::function<std::uint64_t(std::size_t)> count = [&](std::size_t i) -> std::uint64_t {
        if (memo[i] != UINT64_MAX) return memo[i];
        if (open[i]) return 0;  // a cycle is the decoder's bug, not this count's  // a cycle is the decoder's bug, not this count's
        open[i] = true;
        std::uint64_t n = 0;
        for (std::uint32_t m : scene.nodes[i].meshes) n += scene.meshes[m].triangle_count() + scene.meshes[m].vertex_count();
        for (std::uint32_t l : scene.nodes[i].polylines) n += scene.polylines[l].points.size() / 3;
        for (std::uint32_t c : scene.nodes[i].children) n += count(c);
        open[i] = false;
        return memo[i] = n;
    };
    return scene.nodes.empty() ? scene.triangle_count() : count(0);
}

}  // namespace

int main(int argc, char** argv) {
    std::vector<fs::path> dirs;
    std::string encoder_prefix, path_part;
    std::uintmax_t max_bytes = 256u << 10, max_triangles = 30000;
    int jobs = 4;
    bool full = false, profile = false, verbose = false;
    for (int i = 1; i < argc; ++i) {
        const std::string a = argv[i];
        if (a == "--encoder" && i + 1 < argc) encoder_prefix = argv[++i];
        else if (a == "--only" && i + 1 < argc) path_part = argv[++i];
        else if (a == "--max-bytes" && i + 1 < argc) max_bytes = std::uintmax_t(std::atoll(argv[++i]));
        else if (a == "--jobs" && i + 1 < argc) jobs = std::min(4, std::max(1, std::atoi(argv[++i])));
        else if (a == "--max-triangles" && i + 1 < argc) max_triangles = std::uintmax_t(std::atoll(argv[++i]));
        else if (a == "--full") { full = true; max_bytes = 1u << 20; max_triangles = 60000; }  // all stages (repeat, threads, stable) on files up to these sizes
        else if (a == "--huge") { full = true; max_bytes = max_triangles = UINTMAX_MAX; }  // no size limit: minutes, GBs
        else if (a == "--profile") profile = true;
        else if (a == "--verbose") verbose = true;
        else dirs.push_back(a);
    }
    jobs = int(testsupport::capped_threads(unsigned(jobs)));
    std::set<std::string> exts;
    for (const cadcore::Decoder* d : cadcore::decoders())
        for (auto e : d->info().extensions) exts.insert(std::string(e));
    std::vector<Row> rows;
    for (const fs::path& d : dirs)
        for (auto it = fs::recursive_directory_iterator(d, fs::directory_options::skip_permission_denied); it != fs::recursive_directory_iterator(); ++it) {
            if (it->is_directory() && it->path().filename() == "_redundant") { it.disable_recursion_pending(); continue; }  // samples/_redundant: files moved by tools/sample_prune.py
            if (!it->is_regular_file()) continue;
            std::string e = it->path().extension().string();
            if (e.size() < 2) continue;
            e = e.substr(1);
            std::transform(e.begin(), e.end(), e.begin(), ::tolower);
            if (!exts.count(e) || it->path().string().find(path_part) == std::string::npos) continue;
            Row r;
            r.path = it->path();
            r.bytes = it->file_size();
            r.format = e;
            rows.push_back(std::move(r));
        }
    std::sort(rows.begin(), rows.end(), [](const Row& a, const Row& b) { return a.path < b.path; });
    std::vector<Pair> pairs = encoder_pairs();
    pairs.erase(std::remove_if(pairs.begin(), pairs.end(), [&](const Pair& p) { return !encoder_prefix.empty() && p.name.rfind(encoder_prefix, 0) != 0; }), pairs.end());
    for (Pair& p : pairs) p.check_stable = p.check_repeat = p.check_threads = full;

    // Largest files first; scenes under test hold at most kTriangles triangles together (one larger scene runs alone), which
    // bounds the memory whatever the number of workers.
    constexpr std::uint64_t kTriangles = 8000000;
    constexpr std::uint64_t kMaxPlaced = 3000000;  // instances baked: keeps one file under about 10 s and 2 GB for every encoder
    std::vector<std::size_t> order(rows.size());
    for (std::size_t i = 0; i < order.size(); ++i) order[i] = i;
    std::stable_sort(order.begin(), order.end(), [&](std::size_t a, std::size_t b) { return rows[a].bytes > rows[b].bytes; });
    std::mutex gate;
    std::condition_variable freed;
    std::uint64_t held = 0;
    struct Hold {
        std::mutex& m; std::condition_variable& cv; std::uint64_t& held; std::uint64_t n;
        ~Hold() { { std::lock_guard<std::mutex> l(m); held -= n; } cv.notify_all(); }
    };
    std::atomic<std::size_t> next{0};
    auto worker = [&] {
        for (std::size_t k; (k = next++) < rows.size();) {
            Row& row = rows[order[k]];
            if (row.bytes > max_bytes) continue;
            if (verbose) std::fprintf(stderr, "start %s\n", row.path.string().c_str());
            cadcore::Scene scene;
            const auto t0 = std::chrono::steady_clock::now();
            try {
                const auto bytes = gt::read_file(row.path);
                scene = cadcore::decode(cadcore::ByteView(bytes.data(), bytes.size()), row.path.filename().string(), gt::folder_options(row.path.parent_path()));
            } catch (const std::exception& e) {
                row.fate = Fate::Undecodable;
                row.reason = e.what();
                row.decode_ms = ms_since(t0);
                continue;
            }
            row.decode_ms = ms_since(t0);
            if (verbose) std::fprintf(stderr, "  decoded in %.0f ms\n", row.decode_ms);
            row.format = scene.format;
            if (scene.meshes.empty() && scene.polylines.empty()) {
                row.fate = Fate::NoGeometry;
                row.reason = !scene.warnings.empty() ? scene.warnings.front() : !scene.notes.empty() ? "note: " + scene.notes.front() : "no meshes, no polylines, no warning, no note";
                row.reason += " [" + std::to_string(scene.nodes.size()) + " nodes]";
                continue;
            }
            if (scene.triangle_count() > max_triangles) {
                row.fate = Fate::Untested;
                row.reason = std::to_string(scene.triangle_count()) + " triangles";
                continue;
            }
            const std::uint64_t placed = placed_triangles(scene);
            if (verbose) std::fprintf(stderr, "  %zu nodes, %zu stored, %ju placed records\n", scene.nodes.size(), scene.triangle_count(), std::uintmax_t(placed));
            if (placed > kMaxPlaced) {  // the encoders bake every instance: GBs of text
                row.fate = Fate::Untested;
                row.reason = std::to_string(placed) + " placed records (instances baked)";
                continue;
            }
            row.fate = Fate::Tested;
            const std::uint64_t size = std::min<std::uint64_t>(scene.triangle_count() + 1, kTriangles);
            {
                std::unique_lock<std::mutex> l(gate);
                freed.wait(l, [&] { return held + size <= kTriangles; });
                held += size;
            }
            const Hold hold{gate, freed, held, size};
            for (const Pair& p : pairs) row.outcomes.push_back(run_pair(p, scene, 1));
            if (verbose) std::fprintf(stderr, "done %.0f ms total %s\n", ms_since(t0), row.path.filename().string().c_str());
        }
    };
    std::vector<std::thread> pool;
    for (int j = 1; j < jobs; ++j) pool.emplace_back(worker);
    worker();
    for (auto& t : pool) t.join();

    // --- accounting: every file exactly once
    std::map<Fate, std::size_t> fates;
    std::map<std::string, std::map<Fate, std::size_t>> by_format;
    for (const Row& r : rows) {
        ++fates[r.fate];
        ++by_format[r.format][r.fate];
    }
    std::printf("%-14s %8s %8s %8s %8s\n", "decoder", "tested", "no-geom", "undecod", "not run");
    for (const auto& [f, m] : by_format) {
        auto n = [&](Fate k) { const auto it = m.find(k); return it == m.end() ? std::size_t(0) : it->second; };
        std::printf("%-14s %8zu %8zu %8zu %8zu\n", f.c_str(), n(Fate::Tested), n(Fate::NoGeometry), n(Fate::Undecodable), n(Fate::Untested));
    }
    std::printf("%zu files = %zu tested + %zu without geometry + %zu undecodable + %zu not run", rows.size(), fates[Fate::Tested], fates[Fate::NoGeometry],
                fates[Fate::Undecodable], fates[Fate::Untested]);
    if (full) std::printf("\n");
    else std::printf(" (over %ju bytes or %ju triangles)\n", max_bytes, max_triangles);
    if (verbose) {
        for (const Row& r : rows)
            if (r.fate == Fate::Undecodable || r.fate == Fate::NoGeometry)
                std::printf("%s %s (%s): %s\n", r.fate == Fate::Undecodable ? "UNDECODABLE" : "NO-GEOMETRY", r.path.filename().string().c_str(), r.format.c_str(), r.reason.c_str());
    }

    // --- failures by cause
    struct Cause { std::size_t n = 0; std::string example; };
    std::map<std::string, Cause> causes;
    std::map<std::string, std::pair<std::size_t, std::size_t>> by_pair;  // ok, failed
    std::map<std::string, std::map<std::string, std::size_t>> reported;  // feature -> variant -> files whose encode reported it
    std::size_t failed = 0;
    for (const Row& r : rows)
        for (std::size_t k = 0; k < r.outcomes.size(); ++k) {
            const Outcome& o = r.outcomes[k];
            (o.ok() ? by_pair[pairs[k].name].first : by_pair[pairs[k].name].second)++;
            for (const std::string& l : o.losses) ++reported[l.substr(0, l.find(':'))][pairs[k].name];
            if (o.ok()) continue;
            ++failed;
            Cause& c = causes[pairs[k].name + " " + cause_of(o)];
            if (c.n++ == 0) c.example = r.path.filename().string() + ": " + o.describe();
            if (verbose) std::printf("FAIL %-16s %s: %s\n", pairs[k].name.c_str(), r.path.filename().string().c_str(), o.describe().c_str());
        }
    std::printf("\n%-20s %8s %8s\n", "encoder/variant", "ok", "failed");
    for (const auto& [name, t] : by_pair) std::printf("%-20s %8zu %8zu\n", name.c_str(), t.first, t.second);
    std::printf("\nlosses the encoders reported (files per variant):\n");
    for (const auto& [feature, per_pair] : reported) {
        std::printf("  %-18s", feature.c_str());
        for (const auto& [name, n] : per_pair) std::printf(" %s:%zu", name.c_str(), n);
        std::printf("\n");
    }
    if (!causes.empty()) {
        std::printf("\nfailures by cause (%zu in all):\n", failed);
        for (const auto& [name, c] : causes) std::printf("%6zu  %s\n        e.g. %s\n", c.n, name.c_str(), c.example.c_str());
    }

    if (profile) {
        struct Cost { double total = 0, enc = 0, dec = 0, cmp = 0; const Row* row; };
        std::vector<Cost> costs;
        double all = 0, decode = 0, enc = 0, dec = 0, cmp = 0;
        for (const Row& r : rows) {
            Cost c{r.decode_ms, 0, 0, 0, &r};
            for (const Outcome& o : r.outcomes) { c.enc += o.encode_ms; c.dec += o.decode_ms; c.cmp += o.compare_ms; }
            c.total += c.enc + c.dec + c.cmp;
            all += c.total; decode += r.decode_ms; enc += c.enc; dec += c.dec; cmp += c.cmp;
            costs.push_back(c);
        }
        std::sort(costs.begin(), costs.end(), [](const Cost& a, const Cost& b) { return a.total > b.total; });
        std::printf("\ntime (ms, summed over workers): %.0f = file decode %.0f + encode %.0f + decode again %.0f + compare %.0f\n", all, decode, enc, dec, cmp);
        for (std::size_t i = 0; i < std::min<std::size_t>(12, costs.size()); ++i) {
            const Cost& c = costs[i];
            std::printf("  %8.0f  %-34s %10ju bytes  decode %.0f encode %.0f decode2 %.0f compare %.0f\n", c.total, c.row->path.filename().string().c_str(), c.row->bytes,
                        c.row->decode_ms, c.enc, c.dec, c.cmp);
        }
    }
    return failed ? 1 : 0;
}

#else
int main() { return 0; }
#endif
