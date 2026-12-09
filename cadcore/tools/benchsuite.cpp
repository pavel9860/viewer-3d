// cadcli benchsuite: decode (and encode) timing over a corpus, per format, against a recorded baseline.
//
//   cadcli benchsuite PATH... [--list FILE] [--roots DIR] [--threads 1,4] [--budget-ms MS] [--encode] [--raw OUT.tsv]
//                     [--write [BASE.tsv]] [--check [BASE.tsv]] [--speedup K]
//
// PATH: folders (searched recursively for every decodable extension) or files; --list adds the files named
// one per line in FILE. Folders (and every --roots DIR) are the roots for linked CATIA documents. Every timing runs interleaved
// over the thread counts (a slow phase of the machine hits all of them), at least 3 times and until each
// thread count has used --budget-ms (default 100) of wall time, at most 50 times; the minimum wall and the
// minimum process CPU time are kept.
//
// --encode times every encoder and variant on the scene of every file (decoded once, untimed) instead.
// --raw writes one line per file and thread count:
//   decode PATH - - THREADS INPUT_BYTES WALL_MS CPU_MS TRIANGLES
//   encode PATH ENCODER VARIANT THREADS INPUT_BYTES WALL_MS CPU_MS OUTPUT_BYTES
// A baseline line is "content hash, bytes, min wall ms with the most threads" (no paths or names), plus the
// calibration time of the machine that recorded it. --check scales every baseline time by
// calibration_now / calibration_then, fails a file that is > 1.5x (+2 ms) slower or, with --speedup, a
// format whose total is not K times faster. Default baseline: tests/fixtures/bench_baseline.tsv, recorded
// at an old commit by tools/bench_old_new.py.
//
// Public API only: tools/bench_old_new.py compiles this file with -DCADCORE_BENCHSUITE_MAIN against an old
// cadcore to time it the same way (encoders need include/cadcore/encode.hpp).
#include <algorithm>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <filesystem>
#include <fstream>
#include <functional>
#include <map>
#include <set>
#include <sstream>
#include <string>
#include <vector>

#include "cadcore/decode.hpp"
#if __has_include("cadcore/encode.hpp")
#include "cadcore/encode.hpp"
#define CADCORE_BENCH_ENCODE 1
#endif
#include "host.hpp"

namespace fs = std::filesystem;
using namespace cadcore;

namespace {

constexpr const char* kDefaultBaseline = "cadcore/tests/fixtures/bench_baseline.tsv";

double cpu_ms() {
    timespec t{};
    clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &t);
    return double(t.tv_sec) * 1e3 + double(t.tv_nsec) * 1e-6;
}

double wall_ms() { return std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now().time_since_epoch()).count(); }

// Fixed work for machine calibration: a memory-bound part (copies of a buffer larger than the caches)
// and a latency-bound part (a dependent integer chain). The baseline stores its time; a check divides
// the current/baseline ratio out of every timing.
double calibration_ms() {
    static std::vector<std::uint8_t> a(32u << 20, 1), b(32u << 20);
    double best = 1e30;
    for (int rep = 0; rep < 5; ++rep) {
        const double t0 = wall_ms();
        for (int k = 0; k < 4; ++k) {
            std::memcpy(b.data(), a.data(), a.size());
            a[std::size_t(k)] = b[std::size_t(k) * 4099];  // keeps the copies observable
        }
        volatile std::uint64_t sink;
        std::uint64_t x = 88172645463325252ull;
        for (int i = 0; i < 40'000'000; ++i) x = x * 6364136223846793005ull + (x >> 29);
        sink = x;
        (void)sink;
        best = std::min(best, wall_ms() - t0);
    }
    return best;
}

struct Best { double wall = 1e300, cpu = 1e300; };

// Runs body(k) for every thread count k, interleaved; false when a run throws.
bool time_runs(std::size_t counts, double budget_ms, std::vector<Best>& best, const std::function<void(std::size_t)>& body) {
    best.assign(counts, Best{});
    std::vector<double> spent(counts, 0);
    for (int rep = 0; rep < 50; ++rep) {
        bool done = rep >= 3;
        for (std::size_t k = 0; k < counts; ++k) done = done && spent[k] >= budget_ms;
        if (done) break;
        for (std::size_t k = 0; k < counts; ++k) {
            const double c0 = cpu_ms(), w0 = wall_ms();
            try {
                body(k);
            } catch (const std::exception&) {
                return false;  // failures are the corpus command's business
            }
            const double w = wall_ms() - w0;
            spent[k] += w;
            best[k].wall = std::min(best[k].wall, w);
            best[k].cpu = std::min(best[k].cpu, cpu_ms() - c0);
        }
    }
    return true;
}

std::string lower_ext(const fs::path& p) {
    std::string e = p.extension().string();
    if (!e.empty()) e.erase(0, 1);
    std::transform(e.begin(), e.end(), e.begin(), ::tolower);
    return e;
}

}  // namespace

int benchsuite(int argc, char** argv) {
    std::vector<std::string> paths;
    std::string write_to, check_against, raw_to, list;
    std::vector<fs::path> extra_roots;
    std::vector<unsigned> thread_counts{1, 4};
    double speedup = 0, budget_ms = 100;
    bool encode_mode = false;
    for (int i = 2; i < argc; ++i) {
        const std::string a = argv[i];
        // --write / --check take an optional file name (ending in .tsv)
        auto optional_file = [&](std::string& dst) { dst = i + 1 < argc && std::string(argv[i + 1]).ends_with(".tsv") ? argv[++i] : kDefaultBaseline; };
        if (a == "--write") optional_file(write_to);
        else if (a == "--check") optional_file(check_against);
        else if (a == "--speedup" && i + 1 < argc) speedup = std::atof(argv[++i]);
        else if (a == "--budget-ms" && i + 1 < argc) budget_ms = std::atof(argv[++i]);
        else if (a == "--raw" && i + 1 < argc) raw_to = argv[++i];
        else if (a == "--list" && i + 1 < argc) list = argv[++i];
        else if (a == "--roots" && i + 1 < argc) extra_roots.push_back(argv[++i]);
        else if (a == "--encode") encode_mode = true;
        else if (a == "--threads" && i + 1 < argc) {
            thread_counts.clear();
            std::stringstream ss(argv[++i]);
            for (std::string t; std::getline(ss, t, ',');) thread_counts.push_back(unsigned(std::atoi(t.c_str())));
        } else if (a.rfind("--", 0) == 0) {
            std::fprintf(stderr, "benchsuite: unknown option %s\n", a.c_str());
            return 2;
        } else paths.push_back(a);
    }
#ifndef CADCORE_BENCH_ENCODE
    if (encode_mode) {
        std::fprintf(stderr, "benchsuite: this cadcore has no encoders\n");
        return 2;
    }
#endif
    if (thread_counts.empty() || (encode_mode && (!write_to.empty() || !check_against.empty()))) return 2;
    std::set<std::string> exts;
    for (const Decoder* d : decoders())
        for (auto e : d->info().extensions) exts.insert(std::string(e));
    std::vector<fs::path> files, roots;
    for (const auto& p : paths) {
        if (!fs::is_directory(p)) {
            files.push_back(fs::path(p).lexically_normal());
            continue;
        }
        roots.push_back(p);
        for (auto it = fs::recursive_directory_iterator(p, fs::directory_options::skip_permission_denied); it != fs::recursive_directory_iterator(); ++it) {
            if (it->is_directory() && it->path().filename() == "_redundant") { it.disable_recursion_pending(); continue; }  // samples/_redundant: files moved by tools/sample_prune.py
            if (it->is_regular_file() && exts.count(lower_ext(it->path()))) files.push_back(it->path().lexically_normal());
        }
    }
    std::sort(files.begin(), files.end());
    if (!list.empty()) {
        std::ifstream f(list);
        for (std::string line; std::getline(f, line);)
            if (!line.empty()) files.push_back(line);
    }
    roots.insert(roots.end(), extra_roots.begin(), extra_roots.end());
    cadtools::set_document_roots(roots);

    std::map<std::string, double> base;
    double base_calibration = 0;
    if (!check_against.empty()) {
        std::ifstream f(check_against);
        if (!f) { std::fprintf(stderr, "cannot read %s\n", check_against.c_str()); return 2; }
        for (std::string line; std::getline(f, line);) {
            if (line.rfind("# calibration_ms\t", 0) == 0) base_calibration = std::stod(line.substr(17));
            if (line.empty() || line[0] == '#') continue;
            const auto t1 = line.find('\t'), t2 = line.find('\t', t1 + 1);
            base[line.substr(0, t2)] = std::stod(line.substr(t2 + 1));  // key: "hash<TAB>bytes"
        }
    }
    double scale = 1.0;  // > 1: this machine is slower now
    if (!write_to.empty() || !check_against.empty()) {
        const double calibration = calibration_ms();
        if (base_calibration > 0) scale = calibration / base_calibration;
        if (!check_against.empty()) {
            if (base_calibration > 0) std::printf("calibration %.1f ms (baseline %.1f ms): baseline times scaled by %.2f\n", calibration, base_calibration, scale);
            else std::printf("calibration %.1f ms; the baseline holds none: times are not scaled\n", calibration);
        }
        if (!write_to.empty()) base_calibration = calibration;
    }
    std::ofstream out, raw;
    if (!write_to.empty()) {
        out.open(write_to);
        out << "# content hash\tbytes\tmin_ms (cadcli benchsuite: min wall time of the decode with the most threads)\n# calibration_ms\t" << base_calibration << "\n";
    }
    if (!raw_to.empty()) raw.open(raw_to);

    struct Agg { double bytes = 0, wall_s = 0, cpu_s = 0, base_ms = 0, now_ms = 0; int n = 0; };
    std::map<std::string, std::vector<Agg>> by_format;  // per thread count
    int regressions = 0, compared = 0;
    std::vector<Best> best;
    auto add = [&](const std::string& format, std::size_t input_bytes, const double* base_ms) {
        auto& aggs = by_format[format];
        aggs.resize(thread_counts.size());
        for (std::size_t k = 0; k < thread_counts.size(); ++k) {
            Agg& a = aggs[k];
            a.bytes += double(input_bytes);
            a.wall_s += best[k].wall * 1e-3;
            a.cpu_s += best[k].cpu * 1e-3;
            ++a.n;
            if (base_ms) {
                a.base_ms += *base_ms * scale;
                a.now_ms += best[k].wall;
            }
        }
    };
    for (const auto& p : files) {
        const auto bytes = cadtools::read_file(p);
        const ByteView view(bytes.data(), bytes.size());
        const std::string name = p.filename().string();
        if (!encode_mode) {
            std::vector<DecodeOptions> opts;
            for (unsigned t : thread_counts) opts.push_back(cadtools::options_for(p, t));
            std::size_t tris = 0;
            if (!time_runs(thread_counts.size(), budget_ms, best, [&](std::size_t k) { tris = decode(view, name, opts[k]).triangle_count(); })) continue;
            for (std::size_t k = 0; k < thread_counts.size() && raw; ++k)
                raw << "decode\t" << p.string() << "\t-\t-\t" << thread_counts[k] << '\t' << bytes.size() << '\t' << best[k].wall << '\t' << best[k].cpu << '\t' << tris << '\n';
            const std::string key = cadtools::content_key(bytes);
            const auto it = base.find(key);
            const bool known = it != base.end();
            add(lower_ext(p), bytes.size(), known ? &it->second : nullptr);
            if (out) out << key << '\t' << best.back().wall << '\n';
            if (known) {
                ++compared;
                if (best.back().wall > 1.5 * it->second * scale + 2.0) {
                    ++regressions;
                    std::printf("SLOWER %s: %.2f ms (baseline %.2f ms scaled)\n", p.string().c_str(), best.back().wall, it->second * scale);
                }
            }
        }
#ifdef CADCORE_BENCH_ENCODE
        else {
            Scene scene;
            try {
                scene = decode(view, name, cadtools::options_for(p));
            } catch (const std::exception&) {
                continue;
            }
            for (const Encoder* e : encoders()) {
                std::vector<std::string> variants(e->info().variants.begin(), e->info().variants.end());
                if (variants.empty()) variants.emplace_back();
                for (const auto& v : variants) {
                    std::size_t written = 0;
                    if (!time_runs(thread_counts.size(), budget_ms, best, [&](std::size_t k) {
                            EncodeOptions o;
                            o.variant = v;
                            o.threads = thread_counts[k];
                            written = 0;
                            for (const auto& f : e->encode(scene, o).files) written += f.bytes.size();
                        }))
                        continue;
                    const std::string id = std::string(e->info().id) + (v.empty() ? "" : "/" + v);
                    for (std::size_t k = 0; k < thread_counts.size() && raw; ++k)
                        raw << "encode\t" << p.string() << '\t' << e->info().id << '\t' << (v.empty() ? "-" : v) << '\t' << thread_counts[k] << '\t' << bytes.size()
                            << '\t' << best[k].wall << '\t' << best[k].cpu << '\t' << written << '\n';
                    add(id, bytes.size(), nullptr);
                }
            }
        }
#endif
    }
    int slow_formats = 0;
    std::printf("\n%-16s %6s %9s", encode_mode ? "encoder" : "ext", "files", "input MB");
    for (unsigned t : thread_counts) std::printf(" | %2uT MB/s  cpu MB/s  speedup", t);
    std::printf("\n");
    for (const auto& [f, aggs] : by_format) {
        std::printf("%-16s %6d %9.1f", f.c_str(), aggs[0].n, aggs[0].bytes / 1e6);
        bool short_ = false;
        for (std::size_t k = 0; k < aggs.size(); ++k) {
            const Agg& a = aggs[k];
            const double x = a.now_ms > 0 && a.base_ms > 0 ? a.base_ms / a.now_ms : 0;
            std::printf(" | %9.1f %9.1f %7.2fx", a.bytes / 1e6 / a.wall_s, a.bytes / 1e6 / a.cpu_s, x);
            if (k + 1 == aggs.size()) short_ = speedup > 0 && x < speedup;
        }
        slow_formats += short_;
        std::printf("%s\n", short_ ? "  BELOW TARGET" : "");
    }
    if (speedup > 0) std::printf("speedup target %.1fx (vs the run with %u threads): %d formats below\n", speedup, thread_counts.back(), slow_formats);
    if (!check_against.empty()) std::printf("compared %d files with the baseline: %d slower\n", compared, regressions);
    return regressions || slow_formats ? 1 : 0;
}

#ifdef CADCORE_BENCHSUITE_MAIN
int main(int argc, char** argv) {
    if (argc > 1 && std::string(argv[1]) == "calibrate") {
        std::printf("calibration\t%.3f\n", calibration_ms());
        return 0;
    }
    return argc > 1 && std::string(argv[1]) == "benchsuite" ? benchsuite(argc, argv) : 2;
}
#endif
