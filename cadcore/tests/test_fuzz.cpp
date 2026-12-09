// Fuzzing of the hand-written grammars: DXF (ASCII, binary R13+, binary R12), zip, DEFLATE, JSON, XML,
// 3MF (mutated model XML, re-zipped) and, with the corpus, CGM B-rep streams, CATIA R11 SPEC
// products and 3DXML. Deterministic (fixed seeds per target); every input is a mutation of a valid seed:
//   truncation          every prefix of small seeds, spread cuts plus the last bytes of large ones
//   byte flips          1-8 random bit flips / byte replacements (0x00, 0xff, 0x7f, 0x80)
//   length fields       a 4-byte-aligned u32 replaced by 0, 1, 0xffffffff, 0x7fffffff, the file size
//   text lines          (text seeds) a line deleted / duplicated / swapped, a number replaced by an extreme value
// A decoder must return or throw DecodeError within 2 s; anything else (another exception, a slow input,
// a crash) is a failure naming target, mutation, iteration, with the input saved under
// CADCORE_TEST_OUTPUT_DIR/crashers (a crash handler saves the input of a signal too). Fast mode runs
// in about a second; `cadcore_tests --long` (CADCORE_FUZZ_LONG=1) multiplies the iterations by 100.
#include <chrono>
#include <csignal>
#include <cstdio>
#include <cstring>
#include <fcntl.h>
#include <filesystem>
#include <fstream>
#include <functional>
#include <string>
#include <tuple>
#include <unistd.h>
#include <vector>

#include "cadcore/decode.hpp"
#include "codec/inflate.hpp"
#include "codec/json.hpp"
#include "codec/meshopt.hpp"
#include "codec/xml.hpp"
#include "formats/catia/cgm.hpp"
#include "formats/catia/cgm_model.hpp"
#include "formats/zip.hpp"
#include "harness.hpp"
#include "support/fixtures.hpp"
#include "support/meshopt_cases.hpp"
#include "testgen/testgen.hpp"
#include "codec/deflate.hpp"
#include "formats/zip_writer.hpp"

using namespace cadcore;
using Vec = std::vector<std::uint8_t>;

// A zip archive as the std::vector the fuzz seeds and targets use (the writer's Bytes differ only in allocator).
Vec zip_vec(const std::vector<formats::ZipFile>& entries) {
    const cadcore::Bytes z = formats::write_zip(entries);
    return Vec(z.begin(), z.end());
}

namespace {

struct Rng {
    std::uint64_t s;
    explicit Rng(std::uint64_t seed) : s(seed * 0x9E3779B97F4A7C15ull + 1) {}
    std::uint64_t next() { s ^= s << 13; s ^= s >> 7; s ^= s << 17; return s; }
    std::size_t below(std::size_t n) { return n ? std::size_t(next() % n) : 0; }
};

// --- crash capture ---------------------------------------------------------------------------------
thread_local const Vec* g_current = nullptr;
thread_local char g_crash_path[512] = "";

void on_signal(int sig) {
    if (g_current && g_crash_path[0]) {
        const int fd = ::open(g_crash_path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        if (fd >= 0) {
            [[maybe_unused]] const ssize_t n = ::write(fd, g_current->data(), g_current->size());
            ::close(fd);
        }
    }
    ::signal(sig, SIG_DFL);
    ::raise(sig);
}
void install_handlers() {
    static const bool once = [] {
        for (int s : {SIGSEGV, SIGABRT, SIGFPE, SIGBUS, SIGILL}) ::signal(s, on_signal);
        return true;
    }();
    (void)once;
}

std::filesystem::path crash_dir() {
    const std::filesystem::path d = std::filesystem::path(CADCORE_TEST_OUTPUT_DIR) / "crashers";
    std::filesystem::create_directories(d);
    return d;
}

// --- mutations -------------------------------------------------------------------------------------
void flip_bytes(Vec& b, Rng& r) {
    static const std::uint8_t special[] = {0x00, 0xff, 0x7f, 0x80};
    const int n = 1 + int(r.below(8));
    for (int i = 0; i < n && !b.empty(); ++i) {
        const std::size_t at = r.below(b.size());
        if (r.below(2)) b[at] ^= std::uint8_t(1u << r.below(8));
        else b[at] = special[r.below(4)];
    }
}

void length_field(Vec& b, Rng& r) {
    if (b.size() < 4) return;
    const std::uint32_t values[] = {0, 1, 0xffffffffu, 0x7fffffffu, std::uint32_t(b.size()), 0x80000000u, 0x10000u};
    const std::size_t at = r.below(b.size() - 3) & ~std::size_t(3);
    const std::uint32_t v = values[r.below(7)];
    for (int i = 0; i < 4; ++i) b[at + std::size_t(i)] = std::uint8_t(v >> (8 * i));
}

std::vector<std::string> split_lines(const std::string& s) {
    std::vector<std::string> out;
    std::size_t b = 0;
    for (std::size_t i = 0; i <= s.size(); ++i)
        if (i == s.size() || s[i] == '\n') { out.push_back(s.substr(b, i - b)); b = i + 1; }
    return out;
}

Vec text_lines(const Vec& in, Rng& r) {
    static const char* extremes[] = {"0", "-1", "1e308", "-1e308", "nan", "99999999999", "4294967296", "", "1e-320", "2147483648", "-0", "1.5"};
    auto lines = split_lines(std::string(in.begin(), in.end()));
    if (lines.size() < 2) return in;
    const std::size_t a = r.below(lines.size()), b = r.below(lines.size());
    switch (r.below(4)) {
        case 0: lines.erase(lines.begin() + std::ptrdiff_t(a)); break;
        case 1: lines.insert(lines.begin() + std::ptrdiff_t(a), lines[b]); break;
        case 2: std::swap(lines[a], lines[b]); break;
        default: {  // a number token on a line becomes an extreme value
            std::string& l = lines[a];
            std::size_t p = l.find_first_of("0123456789");
            if (p == std::string::npos) { l = extremes[r.below(12)]; break; }
            std::size_t q = l.find_first_not_of("0123456789.eE+-", p);
            l.replace(p, q == std::string::npos ? std::string::npos : q - p, extremes[r.below(12)]);
        }
    }
    std::string out;
    for (std::size_t i = 0; i < lines.size(); ++i) out += lines[i] + (i + 1 < lines.size() ? "\n" : "");
    return Vec(out.begin(), out.end());
}

// --- targets ---------------------------------------------------------------------------------------
struct Seed {
    std::string name;
    Vec bytes;
    bool text = false;
};
using Run = std::function<void(const Vec&)>;

struct Target {
    const char* name;
    std::function<std::vector<Seed>()> seeds;  // may SKIP (corpus seeds)
    Run run;
    // optional: structure-aware mutation of a seed that returns a complete input (e.g. mutate XML, re-zip)
    std::function<Vec(const Seed&, Rng&)> structured = nullptr;
};

Vec to_bytes(const std::string& s) { return Vec(s.begin(), s.end()); }

Seed seed_of(const testgen::Files& f, std::string name, bool text = false) { return {std::move(name), f.front().second, text}; }

void decode_named(const Vec& b, const char* filename) {
    try {
        (void)decode(ByteView(b.data(), b.size()), filename);
    } catch (const DecodeError&) {
    }
}

// All mutations of one seed, `scale` times the fast iteration counts. Failures are CHECKed.
void fuzz(const Target& t, const Seed& seed, int index, int scale) {
    install_handlers();
    Rng rng(std::hash<std::string>{}(std::string(t.name) + seed.name) + std::uint64_t(index));
    int failures = 0;
    std::size_t counter = 0;
    auto exec = [&](const Vec& input, const char* mutation, std::size_t iteration) {
        if (failures >= 3) return;  // enough evidence per seed
        std::snprintf(g_crash_path, sizeof g_crash_path, "%s/%s-%s-%s-%zu.bin", crash_dir().string().c_str(), t.name, seed.name.c_str(), mutation, iteration);
        g_current = &input;
        const auto t0 = std::chrono::steady_clock::now();
        std::string problem;
        try {
            t.run(input);
        } catch (const DecodeError&) {
        } catch (const std::exception& e) {
            problem = std::string("threw ") + e.what();
        } catch (...) {
            problem = "threw a non-exception";
        }
        g_current = nullptr;
        const double sec = std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count();
        if (problem.empty() && sec > 2.0) problem = "took " + std::to_string(sec) + " s";
        ++counter;
        if (!problem.empty()) {
            ++failures;
            std::ofstream(g_crash_path, std::ios::binary).write(reinterpret_cast<const char*>(input.data()), std::streamsize(input.size()));
            CAPTURE(t.name);
            CAPTURE(seed.name);
            CAPTURE(mutation);
            CAPTURE(iteration);
            CAPTURE(problem);
            CAPTURE(g_crash_path);
            CHECK(problem.empty());
        }
    };
    exec(seed.bytes, "original", 0);
    // truncation: every prefix of small seeds, else 96 spread cuts and the last 32 bytes
    {
        const std::size_t n = seed.bytes.size();
        std::vector<std::size_t> cuts;
        if (n > 200000) for (std::size_t k = 0; k < 24; ++k) cuts.push_back(n * k / 24);  // big seeds: each run is slow
        else if (n <= 400) for (std::size_t c = 0; c < n; ++c) cuts.push_back(c);
        else {
            for (std::size_t k = 0; k < 96; ++k) cuts.push_back(n * k / 96);
            for (std::size_t c = n - 32; c < n; ++c) cuts.push_back(c);
        }
        for (std::size_t c : cuts) exec(Vec(seed.bytes.begin(), seed.bytes.begin() + std::ptrdiff_t(c)), "truncate", c);
    }
    const int iters = (seed.bytes.size() > 200000 ? 6 : 150) * scale;
    for (int i = 0; i < iters; ++i) {
        Vec b = seed.bytes;
        flip_bytes(b, rng);
        exec(b, "flip", std::size_t(i));
    }
    for (int i = 0; i < iters / 2; ++i) {
        Vec b = seed.bytes;
        length_field(b, rng);
        exec(b, "length", std::size_t(i));
    }
    if (seed.text)
        for (int i = 0; i < iters; ++i) exec(text_lines(seed.bytes, rng), "lines", std::size_t(i));
    if (t.structured)
        for (int i = 0; i < iters / 2; ++i) exec(t.structured(seed, rng), "structure", std::size_t(i));
    CHECK(counter > 30);  // the mutations really ran
}

int scale() {
    const char* e = std::getenv("CADCORE_FUZZ_LONG");
    return e && std::string(e) != "0" ? 100 : 1;
}

void fuzz_target(const Target& t) {
    const auto seeds = t.seeds();
    for (std::size_t i = 0; i < seeds.size(); ++i) fuzz(t, seeds[i], int(i), scale());
}

// A seed DXF with many entity kinds (the generated parts hold only 3DFACEs).
std::string mixed_dxf() {
    std::string s;
    auto add = [&](const std::string& code, const std::string& value) { s += code + "\n" + value + "\n"; };
    add("0", "SECTION"); add("2", "HEADER"); add("9", "$INSUNITS"); add("70", "4"); add("0", "ENDSEC");
    add("0", "SECTION"); add("2", "TABLES"); add("0", "TABLE"); add("2", "LAYER");
    add("0", "LAYER"); add("2", "L1"); add("70", "0"); add("62", "3"); add("0", "ENDTAB"); add("0", "ENDSEC");
    add("0", "SECTION"); add("2", "BLOCKS"); add("0", "BLOCK"); add("2", "B1"); add("10", "0"); add("20", "0"); add("30", "0");
    add("0", "LINE"); add("10", "0"); add("20", "0"); add("11", "1"); add("21", "1"); add("0", "ENDBLK"); add("0", "ENDSEC");
    add("0", "SECTION"); add("2", "ENTITIES");
    add("0", "LINE"); add("8", "L1"); add("10", "0"); add("20", "0"); add("30", "0"); add("11", "10"); add("21", "5"); add("31", "0");
    add("0", "CIRCLE"); add("10", "5"); add("20", "5"); add("30", "0"); add("40", "2.5");
    add("0", "ARC"); add("10", "5"); add("20", "5"); add("40", "3"); add("50", "10"); add("51", "200");
    add("0", "LWPOLYLINE"); add("90", "3"); add("70", "1"); add("10", "0"); add("20", "0"); add("42", "0.5"); add("10", "4"); add("20", "0"); add("10", "4"); add("20", "3");
    add("0", "ELLIPSE"); add("10", "0"); add("20", "0"); add("30", "0"); add("11", "4"); add("21", "0"); add("31", "0"); add("40", "0.5"); add("41", "0"); add("42", "6.283185");
    add("0", "SPLINE"); add("70", "8"); add("71", "3"); add("72", "8"); add("73", "4");
    for (const char* k : {"0", "0", "0", "0", "1", "1", "1", "1"}) add("40", k);
    for (int i = 0; i < 4; ++i) { add("10", std::to_string(i)); add("20", std::to_string(i * i)); add("30", "0"); }
    add("0", "INSERT"); add("2", "B1"); add("10", "2"); add("20", "2"); add("30", "0"); add("41", "2"); add("42", "2"); add("50", "30");
    add("0", "HATCH"); add("2", "SOLID"); add("70", "1"); add("91", "1"); add("92", "1"); add("93", "3");
    add("72", "1"); add("10", "0"); add("20", "0"); add("11", "3"); add("21", "0");
    add("72", "1"); add("10", "3"); add("20", "0"); add("11", "3"); add("21", "3");
    add("72", "1"); add("10", "3"); add("20", "3"); add("11", "0"); add("21", "0");
    add("0", "3DFACE"); add("10", "0"); add("20", "0"); add("30", "0"); add("11", "1"); add("21", "0"); add("31", "0"); add("12", "1"); add("22", "1"); add("32", "0"); add("13", "0"); add("23", "1"); add("33", "0");
    add("0", "SOLID"); add("10", "0"); add("20", "0"); add("11", "1"); add("21", "0"); add("12", "0"); add("22", "1"); add("13", "1"); add("23", "1"); add("39", "2");
    add("0", "POLYLINE"); add("70", "64"); add("71", "3"); add("72", "1");
    add("0", "VERTEX"); add("10", "0"); add("20", "0"); add("30", "0"); add("70", "192");
    add("0", "VERTEX"); add("10", "1"); add("20", "0"); add("30", "0"); add("70", "192");
    add("0", "VERTEX"); add("10", "0"); add("20", "1"); add("30", "0"); add("70", "192");
    add("0", "VERTEX"); add("70", "128"); add("71", "1"); add("72", "2"); add("73", "3");
    add("0", "SEQEND");
    add("0", "ENDSEC"); add("0", "EOF");
    return s;
}

std::string mixed_json() {
    return R"({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1]}],"nodes":[{"mesh":0,"name":"café 😀","translation":[1.5e0,-2E-3,3]},{"children":[],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}],
"meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1,"mode":4,"material":0}]}],"buffers":[{"byteLength":0,"uri":"data:application/octet-stream;base64,AAAA"}],
"materials":[{"pbrMetallicRoughness":{"baseColorFactor":[0.5,0.25,1,1]}}],"extra":[true,false,null,"a\\b\"c\/d",12345678901234567890,-0.0,1e999]})";
}

std::string mixed_xml() {
    return "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE model [<!ENTITY e \"x\">]>\n<!-- c --><ns:model xmlns:ns=\"u\" unit='millimeter'><resources>"
           "<object id=\"1\" type=\"model\"><mesh><vertices><vertex x=\"0\" y=\"0\" z=\"0\"/><vertex x=\"1\" y=\"0\" z=\"0\"/><vertex x=\"0\" y=\"1\" z=\"0\"/></vertices>"
           "<triangles><triangle v1=\"0\" v2=\"1\" v3=\"2\"/></triangles></mesh></object></resources><build><item objectid=\"1\"/></build>"
           "<t>a &amp; b &#65; &#x42; <![CDATA[<raw>]]></t></ns:model>";
}

void walk_xml(const xml::Element& e, int depth) {
    if (depth > 600) return;
    for (const xml::Element* c : e.children) walk_xml(*c, depth + 1);
    (void)e.attr("id");
    (void)e.child("mesh");
}

// 3MF: the model XML mutated as text, the archive written again, so the zip layer stays valid.
Vec mutate_3mf(const Seed& seed, Rng& rng) {
    formats::ZipArchive zip(ByteView(seed.bytes.data(), seed.bytes.size()));
    std::vector<std::string> names, texts;
    for (const std::string& name : zip.names()) {
        auto data = zip.read(name);
        std::string text(data->begin(), data->end());
        if (name.find(".model") != std::string::npos) {
            Vec m = text_lines(Vec(text.begin(), text.end()), rng);  // few lines: also split on '>' below
            if (rng.below(2)) {
                std::string s(text);
                const std::size_t at = s.find_first_of("<>", rng.below(s.size()));
                if (at != std::string::npos) s.erase(at, 1 + rng.below(3));
                m = Vec(s.begin(), s.end());
            }
            text.assign(m.begin(), m.end());
        }
        names.push_back(name);
        texts.push_back(std::move(text));
    }
    std::vector<formats::ZipFile> entries;
    for (std::size_t i = 0; i < names.size(); ++i) entries.push_back({names[i], ByteView(texts[i].data(), texts[i].size()), formats::ZipMethod::Deflate});
    return zip_vec(entries);
}

std::vector<Target> targets() {
    const auto models = testgen::canonical_models();
    const testgen::Model& cube = models[0];
    const testgen::Model& cyl = models[1];
    auto variant = [](const char* id) -> const testgen::Variant& {
        for (const auto& v : testgen::variants())
            if (v.id == id) return v;
        throw std::runtime_error("no variant");
    };
    std::vector<Target> out;
    out.push_back({"dxf-ascii", [=] {
                       return std::vector<Seed>{seed_of(variant("dxf-ascii").write(cube), "cube", true), seed_of(variant("dxf-ascii").write(cyl), "cylinder", true),
                                                {"mixed", to_bytes(mixed_dxf()), true}};
                   },
                   [](const Vec& b) { decode_named(b, "t.dxf"); }});
    out.push_back({"dxf-binary", [=] {
                       return std::vector<Seed>{seed_of(variant("dxf-binary").write(cube), "r13"), seed_of(variant("dxf-binary-r12").write(cube), "r12"),
                                                seed_of(variant("dxf-binary").write(cyl), "r13-cylinder")};
                   },
                   [](const Vec& b) { decode_named(b, "t.dxf"); }});
    out.push_back({"zip", [=] {
                       Vec a(300), b(5000);
                       for (std::size_t i = 0; i < a.size(); ++i) a[i] = std::uint8_t(i * 7);
                       for (std::size_t i = 0; i < b.size(); ++i) b[i] = std::uint8_t((i / 13) ^ (i % 5));
                       const std::string xml = mixed_xml();
                       const auto view = [](const Vec& v) { return ByteView(v.data(), v.size()); };
                       using formats::ZipMethod;
                       return std::vector<Seed>{{"mixed", zip_vec({{"dir/a.bin", view(a), ZipMethod::Deflate}, {"b.txt", view(b), ZipMethod::Stored},
                                                                              {"c.xml", ByteView(xml.data(), xml.size()), ZipMethod::Deflate}}), false}};
                   },
                   [](const Vec& b) {
                       formats::ZipArchive zip(ByteView(b.data(), b.size()));
                       for (const std::string& n : zip.names()) (void)zip.read(n);
                   }});
    out.push_back({"inflate", [=] {
                       Vec plain(4000);
                       for (std::size_t i = 0; i < plain.size(); ++i) plain[i] = std::uint8_t((i * i) >> 5);
                       std::string rep;
                       for (int i = 0; i < 200; ++i) rep += "vertex 0.125 -3.5e2 endloop\n";
                       return std::vector<Seed>{{"noise", codec::deflate(plain.data(), plain.size(), {.blocks = codec::BlockKind::Fixed}), false},
                                                {"repetitive", codec::deflate(reinterpret_cast<const std::uint8_t*>(rep.data()), rep.size(), {.blocks = codec::BlockKind::Dynamic}), false},
                                                {"stored", Vec{0x01, 0x05, 0x00, 0xfa, 0xff, 'h', 'e', 'l', 'l', 'o'}, false}};
                   },
                   [](const Vec& b) {
                       (void)codec::inflate(ByteView(b.data(), b.size()), 0, std::size_t(1) << 24);
                       (void)codec::inflate_parallel(ByteView(b.data(), b.size()), 0, std::size_t(1) << 24, 2);
                   }});
    out.push_back({"json", [] { return std::vector<Seed>{{"gltf-like", to_bytes(mixed_json()), true}}; },
                   [](const Vec& b) { (void)json::parse(std::string_view(reinterpret_cast<const char*>(b.data()), b.size())); }});
    out.push_back({"xml", [] { return std::vector<Seed>{{"model", to_bytes(mixed_xml()), true}}; },
                   [](const Vec& b) {
                       xml::Document doc(ByteView(b.data(), b.size()), {"vertices", "triangles"});
                       walk_xml(doc.root(), 0);
                   }});
    out.push_back({"3mf", [=] { return std::vector<Seed>{seed_of(variant("3mf").write(cube), "cube"), seed_of(variant("3mf").write(cyl), "cylinder")}; },
                   [](const Vec& b) { decode_named(b, "t.3mf"); }, mutate_3mf});
    out.push_back({"gltf", [=] { return std::vector<Seed>{seed_of(variant("gltf").write(cube), "cube", true), seed_of(variant("glb").write(cyl), "glb")}; },
                   [](const Vec& b) { decode_named(b, b.size() > 3 && b[0] == 'g' ? "t.glb" : "t.gltf"); }});
    out.push_back({"meshopt", [] {
                       std::vector<Seed> seeds;
                       for (const auto& c : testsupport::meshopt_cases())
                           if (!c.expected.empty()) seeds.push_back({c.name, c.stream, false});
                       return seeds;
                   },
                   [](const Vec& b) {
                       using namespace codec::meshopt;
                       // the stream's own header picks the mode the decoder is meant for; the others must reject it
                       for (const auto& [mode, count, stride] : {std::tuple{Mode::Attributes, 17, 4}, {Mode::Attributes, 2, 8}, {Mode::Triangles, 6, 2}, {Mode::Indices, 4, 4}}) {
                           try {
                               (void)decode(ByteView(b.data(), b.size()), std::size_t(count), std::size_t(stride), mode, Filter::None);
                           } catch (const DecodeError&) {
                           }
                       }
                   }});
    return out;
}

// The seed lists are built per case, outside the table, so SKIPs of corpus targets stay local.
}  // namespace

// Generated seeds: a few seconds in total, in 7 cases so they run in parallel.
#define FUZZ_CASE(label, idx) \
    TEST_CASE_L("fuzz grammar: " label, "fuzz") { fuzz_target(targets()[idx]); }
FUZZ_CASE("DXF ASCII (generated parts and every entity kind)", 0)
FUZZ_CASE("DXF binary R13+ and R12", 1)
FUZZ_CASE("zip reader", 2)
FUZZ_CASE("DEFLATE decoder (serial and parallel)", 3)
FUZZ_CASE("JSON parser", 4)
FUZZ_CASE("XML parser (raw elements, entities, CDATA, DOCTYPE)", 5)
FUZZ_CASE("3MF (mutated model XML in a valid archive)", 6)
FUZZ_CASE("glTF / GLB", 7)
FUZZ_CASE("meshopt streams (attributes, triangles, indices)", 8)

// --- corpus seeds: the CATIA grammars ---------------------------------------------------------------
namespace {

void fuzz_corpus(const char* name, std::initializer_list<const char*> keys, const Run& run, bool whole_file) {
    std::vector<Seed> seeds;
    for (const char* key : keys) {
        Vec file = testsupport::read_file(testsupport::local(key));
        if (!whole_file) {  // the CGM stream alone: mutations land in the B-rep records
            if (const auto st = formats::catia::cgm::find_stream(ByteView(file.data(), file.size()))) file = *st;
        }
        seeds.push_back({key, std::move(file), false});
    }
    fuzz_target({name, [&] { return seeds; }, run});
}

}  // namespace

TEST_CASE_L("fuzz grammar: CGM framing and B-rep decode of corpus parts", "corpus,fuzz") {
    namespace cgm = formats::catia::cgm;
    fuzz_corpus("cgm", {"cgm.part.1", "cgm.part.2", "cgm.part.3"},
                [](const Vec& b) {
                    const cgm::Stream s = cgm::frame(ByteView(b.data(), b.size()));
                    (void)cgm::decode(s);
                },
                false);
}

TEST_CASE_L("fuzz grammar: CATIA R11 SPEC products (whole files)", "corpus,fuzz") {
    fuzz_corpus("catproduct", {"spec.1", "spec.2", "spec.3"}, [](const Vec& b) { decode_named(b, "p.CATProduct"); }, true);
}

TEST_CASE_L("fuzz grammar: CATParts (whole files, store, OSM and tessellation)", "corpus,fuzz") {
    fuzz_corpus("catpart", {"cgm.part.1", "cgm.part.2"}, [](const Vec& b) { decode_named(b, "p.CATPart"); }, true);
}

TEST_CASE_L("fuzz grammar: 3DXML archive of the corpus", "corpus,fuzz") {
    fuzz_corpus("3dxml", {"3dxml.1"}, [](const Vec& b) { decode_named(b, "p.3dxml"); }, true);
}
