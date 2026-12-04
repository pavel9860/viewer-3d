// Speed and complexity tests (separate binary: cadcore_perf).
//
// Complexity: every format variant decodes generated models whose size doubles three times
// (long strips, one face per quad, many instances). The decode time is the minimum of
// repeated runs; the growth exponent of time against input size (least squares on log-log)
// must stay near 1 (linear). The exponent is a ratio, so it does not depend on machine speed.
//
// Speed: the throughput at the largest size must stay above a floor set at about a quarter
// of the speed measured when the floors were set (2026-11-22, release build). Floors catch
// gross regressions only; `cadcli benchsuite --check` compares against a per-machine
// baseline for finer tracking. Sanitizer builds skip the floors (not the exponents).
#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <filesystem>
#include <fstream>
#include <functional>
#include <iomanip>
#include <iterator>
#include <sstream>
#include <map>
#include <string>
#include <vector>

#include "cadcore/decode.hpp"
#include "cadcore/encode.hpp"
#include "cadcore/stats.hpp"
#include "formats/catia/cgm.hpp"
#include "formats/catia/cgm_model.hpp"
#include "harness.hpp"
#include "support/fixtures.hpp"
#include "support/timing.hpp"
#ifdef CADCORE_HAS_ENCODE
#include "support/encode_adapter.hpp"
#endif
#include "testgen/testgen.hpp"

using namespace cadcore;
using namespace cadcore::testgen;

using testsupport::Timing;
using testsupport::kMaxExponent;
using testsupport::kSanitized;
using testsupport::exponent;

namespace {

Timing time_decode(const Files& files, bool largest) {
    const auto& main = files.front();
    Timing t;
    for (const auto& f : files) t.bytes += f.second.size();
    const ByteView v(main.second.data(), main.second.size());
    DecodeOptions opt;
    opt.load_resource = [&](std::string_view path) -> std::optional<std::vector<std::uint8_t>> {
        for (const auto& [name, bytes] : files)
            if (name == path) return bytes;
        return std::nullopt;
    };
    t.triangles = measure(decode(v, main.first, opt)).triangles;  // warm-up + result check
    const auto run = [&] {
        if (decode(v, main.first, opt).meshes.empty()) throw std::runtime_error("empty decode");
    };
    if (largest) t.wall = testsupport::min_seconds(run, testsupport::wall_seconds);
    opt.threads = 1;
    t.seconds = testsupport::min_seconds(run, testsupport::thread_cpu_seconds);
    return t;
}

// Minimum input MB/s at the largest size: a quarter of the slowest family measured on
// 2026-11-22 (release, -O2). 3MF is measured against its compressed size (~7x smaller).
double floor_mbps(const std::string& id) {
    static const std::map<std::string, double> floors = {
        {"stl-binary", 800}, {"stl-ascii", 90}, {"obj", 35}, {"ply-ascii", 30}, {"ply-le", 45}, {"ply-be", 70},
        {"off-ascii", 55}, {"off-binary", 240}, {"gltf", 6}, {"glb", 5}, {"3mf", 1.3}, {"catpart", 25},
    };
    for (const auto& [prefix, mbps] : floors)
        if (id.rfind(prefix, 0) == 0) return mbps;
    return 5;
}

struct Family {
    const char* name;
    std::vector<Model> (*models)();
    bool instanced;
};

std::vector<Model> strips() { return {grid_model(128, false), grid_model(181, false), grid_model(256, false), grid_model(362, false)}; }
std::vector<Model> quads() { return {grid_model(64, true), grid_model(90, true), grid_model(128, true), grid_model(181, true)}; }
std::vector<Model> nodes() { return {instances_model(1000), instances_model(2000), instances_model(4000), instances_model(8000)}; }

void run_family(const Family& fam) {
    const auto models = fam.models();
    for (const Variant& v : variants()) {
        if (fam.instanced && v.id.rfind("catpart", 0) == 0) continue;  // CATPart has no instances
        CAPTURE(fam.name);
        CAPTURE(v.id);
        std::vector<Files> files;
        for (const Model& m : models) files.push_back(v.write(m));
        const testsupport::Series series = testsupport::best_series(
            models.size(),
            [&](std::size_t i) {
                Timing t;
                REQUIRE_NOTHROW(t = time_decode(files[i], i + 1 == models.size()));
                CHECK(t.triangles == models[i].expected.triangles);
                return t;
            },
            floor_mbps(v.id));
        const std::vector<Timing>& ts = series.runs;
        const double e = series.exponent, mbps = series.mbps;
        const Timing& big = ts.back();
        CAPTURE(e);
        CAPTURE(mbps);
        std::fflush(stderr);
        std::printf("  %-8s %-20s exponent %.2f   %8.2f ms  %8.1f MB/s  %9zu triangles\n", fam.name, v.id.c_str(), e, big.wall * 1e3, mbps,
                    big.triangles);
        std::fflush(stdout);
        CHECK(e <= kMaxExponent);
        if (!kSanitized) CHECK(mbps >= floor_mbps(v.id));
    }
}

#ifdef CADCORE_HAS_ENCODE
// Encoder floors (output MB/s at the largest size) from fixtures/encode_floors.tsv ("pair<TAB>MB/s");
// a quarter of the throughput measured on a quiet machine, like the decode floors (see floor_mbps), set
// when an encoder lands. A pair without an entry is checked for its exponent only and flagged in the log.
double encode_floor(const std::string& pair) {
    std::ifstream f(std::string(CADCORE_FIXTURES_DIR) + "/encode_floors.tsv");
    for (std::string line; std::getline(f, line);) {
        const auto tab = line.find('\t');
        if (line.empty() || line[0] == '#' || tab == std::string::npos) continue;
        if (line.substr(0, tab) == pair) return std::stod(line.substr(tab + 1));
    }
    return 0;
}

void run_encode_family(const Family& fam) {
    const auto models = fam.models();
    std::vector<Scene> scenes;
    for (const Model& m : models) scenes.push_back(testsupport::rt::scene_from_model(m));
    for (const testsupport::rt::Pair& pair : testsupport::rt::encoder_pairs()) {
        CAPTURE(fam.name);
        CAPTURE(pair.name);
        const double floor = encode_floor(pair.name);
        const testsupport::Series series = testsupport::best_series(
            scenes.size(),
            [&](std::size_t i) {
                Timing t;
                for (const auto& f : pair.encode(scenes[i], 0).files) t.bytes += f.second.size();  // also the warm-up
                t.triangles = models[i].expected.triangles;
                if (i + 1 == scenes.size()) t.wall = testsupport::min_seconds([&] { (void)pair.encode(scenes[i], 0); }, testsupport::wall_seconds);
                t.seconds = testsupport::min_seconds([&] { (void)pair.encode(scenes[i], 1); }, testsupport::thread_cpu_seconds);
                return t;
            },
            floor);
        std::printf("  %-8s %-20s exponent %.2f   %8.2f ms  %8.1f MB/s%s\n", fam.name, pair.name.c_str(), series.exponent, series.runs.back().wall * 1e3,
                    series.mbps, floor > 0 ? "" : "  (no floor recorded)");
        CHECK(series.exponent <= kMaxExponent);
        if (!kSanitized) CHECK(series.mbps >= floor);
    }
}
#endif

}  // namespace

TEST_CASE("decode time grows linearly: long strips") { run_family({"strips", strips, false}); }
TEST_CASE("decode time grows linearly: one face per quad") { run_family({"quads", quads, false}); }
TEST_CASE("decode time grows linearly: many instances") { run_family({"nodes", nodes, true}); }

// CATIA CGM B-rep decode (stream location, framing, compact transcoding, B-rep) on corpus parts of one
// family (2014Fall / 2015Fall) whose record counts span two orders of magnitude; skipped without the
// samples. Floor: a quarter of the records/s measured on 2026-11-27 (release).
TEST_CASE("CGM decode time grows linearly with records") {
    namespace cgm = cadcore::formats::catia::cgm;
    const char* parts[] = {  // manifest keys
        "perf.cgm.1",  // ~1.3k records
        "perf.cgm.2",  // ~5.3k
        "perf.cgm.3",  // ~17k
        "perf.cgm.4",  // ~53k
        "perf.cgm.5",  // ~134k
        "perf.cgm.6",  // ~225k
    };
    std::vector<Timing> ts;
    for (const char* key : parts) {
        const std::vector<std::uint8_t> file = testsupport::read_file(testsupport::local(key));
        Timing t;
        double total = 0;
        t.seconds = 1e30;
        for (int rep = 0; rep < 15 && (rep < 3 || total < 0.3); ++rep) {
            const auto t0 = std::chrono::steady_clock::now();
            const auto st = cgm::find_stream(ByteView(file.data(), file.size()));
            REQUIRE(st.has_value());
            const cgm::Stream s = cgm::frame(ByteView(st->data(), st->size()));
            const cgm::Ir ir = cgm::decode(s);
            const double dt = std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count();
            t.bytes = s.records.size();  // the exponent's size: records
            t.triangles = ir.faces.size();
            REQUIRE(!ir.faces.empty());
            t.seconds = std::min(t.seconds, dt);
            total += dt;
        }
        ts.push_back(t);
    }
    const double e = exponent(ts), rate = double(ts.back().bytes) / ts.back().seconds;
    CAPTURE(e);
    CAPTURE(rate);
    std::printf("  cgm      2014-15 corpus        exponent %.2f   %8.2f ms  %8.0f records/s  %9zu faces\n", e, ts.back().seconds * 1e3, rate, ts.back().triangles);
    CHECK(e <= kMaxExponent);
    if (!kSanitized) CHECK(rate >= 250e3);
}

#ifdef CADCORE_HAS_ENCODE
TEST_CASE("encode time grows linearly: long strips") { run_encode_family({"strips", strips, false}); }
TEST_CASE("encode time grows linearly: one face per quad") { run_encode_family({"quads", quads, false}); }
TEST_CASE("encode time grows linearly: many instances") { run_encode_family({"nodes", nodes, true}); }
#endif
// --- encoders ---------------------------------------------------------------------------------------
//
// Throughput (output MB/s) and growth of every STL / OBJ / PLY / OFF encoder variant on the strip models,
// with one and with two threads, against the straightforward test writers of testgen (the baseline the
// encoders replace). Scenes are decoded from the test writers' own files, so both write the same triangles.
namespace {

struct EncodeCase {
    const char* testgen_id;
    const char* encoder;
    const char* variant;
};

// The classic way to write ASCII STL: one ostringstream, one formatted insertion per value (shortest
// round-trip text needs setprecision(9) on floats; that is also what makes it slow).
std::string naive_stl_ascii(const Scene& scene) {
    std::ostringstream o;
    o << std::setprecision(9);
    for (const Mesh& m : scene.meshes) {
        o << "solid " << m.name << "\n";
        for (std::size_t t = 0; t < m.triangle_count(); ++t) {
            o << "  facet normal 0 0 0\n    outer loop\n";
            for (int k = 0; k < 3; ++k) {
                const float* p = &m.positions[std::size_t(m.indices[t * 3 + std::size_t(k)]) * 3];
                o << "      vertex " << p[0] << " " << p[1] << " " << p[2] << "\n";
            }
            o << "    endloop\n  endfacet\n";
        }
        o << "endsolid " << m.name << "\n";
    }
    return o.str();
}

double best_seconds(const std::function<void()>& fn) { return testsupport::min_seconds(fn, testsupport::wall_seconds, 3, 15, 0.05); }
double best_cpu_seconds(const std::function<void()>& fn) { return testsupport::min_seconds(fn, testsupport::thread_cpu_seconds, 3, 15, 0.05); }  // one thread

}  // namespace

// Minimum output MB/s of one thread at the largest size: a quarter of the speed measured on 2026-11-27 (release).
double encode_floor_mbps(const std::string& id) {
    static const std::map<std::string, double> floors = {
        {"stl-binary", 600}, {"stl-ascii", 55}, {"obj", 70}, {"ply-ascii", 45}, {"ply-le", 700}, {"ply-be", 700}, {"off-ascii", 38}, {"off-binary", 650},
    };
    return floors.at(id);
}

TEST_CASE("encode ASCII STL against the ostringstream way") {
    const Model model = strips().back();
    DecodeOptions dopt;
    const Files files = write_stl_ascii(model);
    const Scene scene = decode(ByteView(files.front().second.data(), files.front().second.size()), files.front().first, dopt);
    std::size_t naive_bytes = 0;
    const double naive = best_cpu_seconds([&] { naive_bytes = naive_stl_ascii(scene).size(); });
    EncodeOptions opt;
    opt.variant = "ascii";
    opt.threads = 1;
    const double one = best_cpu_seconds([&] { (void)encode(scene, "stl", opt); });
    opt.threads = 2;
    const double two = best_seconds([&] { (void)encode(scene, "stl", opt); });
    std::printf("  encode   ascii STL vs ostringstream (%zu triangles): %.0f ms, ours %.0f ms (%.1fx) with 1 thread, %.0f ms (%.1fx) with 2\n", scene.triangle_count(),
                naive * 1e3, one * 1e3, naive / one, two * 1e3, naive / two);
    CHECK(naive_bytes > 0);
    if (!kSanitized) CHECK(naive / one >= 3);  // measured 3.8x to 5x with one thread, 5x to 7x with two (loaded machine)
}

TEST_CASE("encode time grows linearly and beats the straightforward writers") {
    const EncodeCase cases[] = {
        {"stl-binary", "stl", "binary"}, {"stl-ascii", "stl", "ascii"}, {"obj", "obj", ""},          {"ply-ascii", "ply", "ascii"},
        {"ply-le", "ply", "binary-le"},  {"ply-be", "ply", "binary-be"}, {"off-ascii", "off", "ascii"}, {"off-binary", "off", "binary"},
    };
    const auto models = strips();
    std::printf("  encode   %-12s %9s %12s %12s %10s\n", "variant", "exponent", "1 thread", "2 threads", "vs testgen");
    for (const EncodeCase& c : cases) {
        const Variant* variant = nullptr;
        for (const Variant& v : variants())
            if (v.id == c.testgen_id) variant = &v;
        REQUIRE(variant != nullptr);
        CAPTURE(c.testgen_id);
        double mbps1 = 0, mbps2 = 0, speedup = 0;
        const double floor = kSanitized ? 0 : encode_floor_mbps(c.testgen_id);
        const testsupport::Series series = testsupport::best_series(models.size(), [&](std::size_t i) {
            const Files files = variant->write(models[i]);
            DecodeOptions dopt;
            dopt.load_resource = [&](std::string_view path) -> std::optional<std::vector<std::uint8_t>> {
                for (const auto& [name, bytes] : files)
                    if (name == path) return bytes;
                return std::nullopt;
            };
            const Scene scene = decode(ByteView(files.front().second.data(), files.front().second.size()), files.front().first, dopt);
            EncodeOptions opt;
            opt.variant = c.variant;
            opt.threads = 1;
            Timing t;
            t.seconds = best_cpu_seconds([&] {
                const EncodeResult r = encode(scene, c.encoder, opt);
                t.bytes = 0;
                for (const OutputFile& f : r.files) t.bytes += f.bytes.size();
            });
            if (i + 1 == models.size()) {
                opt.threads = 2;
                mbps2 = std::max(mbps2, double(t.bytes) / 1e6 / best_seconds([&] { (void)encode(scene, c.encoder, opt); }));
                speedup = std::max(speedup, best_cpu_seconds([&] { (void)variant->write(models[i]); }) / t.seconds);
            }
            return t;
        }, floor);
        mbps1 = series.mbps;
        const double e = series.exponent;
        std::printf("  encode   %-12s %9.2f %9.0f MB/s %9.0f MB/s %9.1fx\n", c.testgen_id, e, mbps1, mbps2, speedup);
        if (!kSanitized) CHECK(mbps1 >= encode_floor_mbps(c.testgen_id));
        std::fflush(stdout);
        CHECK(e <= kMaxExponent);
    }
}
