// cadcli — command line front end.
//
//   cadcli info FILE...            decode, print one JSON line per file
//   cadcli gen OUT_DIR             write every canonical test part in every format
//   cadcli corpus DIR... [--json]  decode every file with a known extension, report per format;
//                                  files under */invalid/* or *MUSTFAIL* are expected to fail
//   cadcli compare A B TOL         match world triangles (or points) of A and B within TOL
//   cadcli triangles FILE          print world triangles, one per line
//   cadcli viewmesh FILE OUT.mesh  the viewer's mesh file with the instance tree (web/preview.html opens it)
//   cadcli ply FILE OUT.ply        write the assembled world-space triangles with face colours
//   cadcli dxfcheck FILE...        decoded bounding box against AutoCAD's stored extents
//   cadcli svg FILE OUT.svg [PX]   top view (x right, y up) of triangles, polylines and points, for review
//   cadcli convert IN OUT [--format ID] [--variant V] [--threads N] [--strict]
//                                  decode IN, encode to OUT (format from --format or OUT's extension); side files
//                                  go next to OUT; the losses are printed, --strict fails when there are any
//   cadcli roundtrip PATH... [--max-mb N] [--threads N]
//                                  for every file an encoder exists for: decode, encode (every variant), decode again,
//                                  compare with the first decode; prints the mismatches and a summary per variant
//   cadcli benchsuite PATH... [--encode] [--threads A,B] [--raw F] [--write BASE.tsv] [--check BASE.tsv] [--speedup K]
//                                  decode (or encode) time of every file per format; see tools/benchsuite.cpp
#include <algorithm>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <ctime>
#include <filesystem>
#include <fstream>
#include <functional>
#include <iostream>
#include <map>
#include <set>
#include <sstream>
#include <string>

#include "cadcore/catia.hpp"
#include "cadcore/compare.hpp"
#include "cadcore/decode.hpp"
#include "cadcore/encode.hpp"
#include "cadcore/stats.hpp"
#include "encode/catpart/cgm_from_ir.hpp"
#include "encode/catpart/ir_compare.hpp"
#include "encode/catpart/mfbrp.hpp"
#include "encode/catpart/osmx.hpp"
#include "encode/round_trip.hpp"
#include "encode/v5_store.hpp"
#include <array>
#include "formats/catia/data.hpp"
#include "encode/catpart/cgm_writer.hpp"
#include "cadcore/stats.hpp"
#include "formats/catia/cgm_model.hpp"
#include "formats/catia/cgm_compact.hpp"
#include "formats/catia/osm.hpp"
#include "formats/catia/spec.hpp"
#include "formats/catia/store.hpp"
#include "formats/dxf/document.hpp"
#include "formats/dxf/groups.hpp"
#include "formats/dxf/geometry.hpp"
#include "testgen/testgen.hpp"
#include "host.hpp"

int benchsuite(int argc, char** argv);  // benchsuite.cpp

namespace fs = std::filesystem;
using namespace cadcore;

using cadtools::options_for;

// Byte-equal whatever the allocators.
template <class A, class B> bool bytes_equal(const A& a, const B& b) { return a.size() == b.size() && std::equal(a.begin(), a.end(), b.begin()); }
using cadtools::read_file;

static std::string json_escape(const std::string& s) {
    std::string o;
    for (char c : s) {
        if (c == '"' || c == '\\') { o += '\\'; o += c; }
        else if (static_cast<unsigned char>(c) < 0x20) o += ' ';
        else o += c;
    }
    return o;
}

struct Outcome {
    bool ok = false;
    std::string error, format;
    std::size_t triangles = 0, meshes = 0, warnings = 0;
    std::string first_warning;
    double ms = 0;
};

static Outcome run(const fs::path& p) {
    Outcome o;
    auto bytes = read_file(p);
    auto t0 = std::chrono::steady_clock::now();
    try {
        Scene s = decode(ByteView(bytes.data(), bytes.size()), p.filename().string(), options_for(p));
        o.ok = true;
        o.format = s.format;
        o.triangles = measure(s).triangles;
        o.meshes = s.meshes.size();
        o.warnings = s.warnings.size();
        if (!s.warnings.empty()) o.first_warning = s.warnings.front();
    } catch (const DecodeError& e) {
        o.error = e.what();
    } catch (const std::exception& e) {
        o.error = std::string("INTERNAL: ") + e.what();
    }
    o.ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
    return o;
}

static int cmd_info(int argc, char** argv) {
    for (int i = 2; i < argc; ++i) {
        fs::path p = argv[i];
        auto bytes = read_file(p);
        try {
            Scene s = decode(ByteView(bytes.data(), bytes.size()), p.filename().string(), options_for(p));
            SceneStats st = measure(s);
            std::printf("{\"file\":\"%s\",\"format\":\"%s\",\"meshes\":%zu,\"nodes\":%zu,\"instances\":%zu,\"triangles\":%zu,\"area\":%.6g,"
                        "\"volume\":%.6g,\"bbox\":[%.6g,%.6g,%.6g,%.6g,%.6g,%.6g],\"unit_to_mm\":%g,\"warnings\":[",
                        json_escape(p.string()).c_str(), s.format.c_str(), s.meshes.size(), s.nodes.size(), st.instances, st.triangles, st.area,
                        st.signed_volume, st.min[0], st.min[1], st.min[2], st.max[0], st.max[1], st.max[2], s.unit_to_mm);
            for (std::size_t k = 0; k < s.warnings.size(); ++k) std::printf("%s\"%s\"", k ? "," : "", json_escape(s.warnings[k]).c_str());
            std::printf("]}\n");
        } catch (const DecodeError& e) {
            std::printf("{\"file\":\"%s\",\"error\":\"%s\"}\n", json_escape(p.string()).c_str(), json_escape(e.what()).c_str());
        }
    }
    return 0;
}

static int cmd_gen(int argc, char** argv) {
    if (argc < 3) return 2;
    fs::path out = argv[2];
    int n = 0;
    for (const auto& m : testgen::canonical_models())
        for (const auto& v : testgen::variants()) {
            if (v.id.rfind("catpart", 0) == 0 && !m.instances.empty()) continue;
            if (v.id == "catpart-r17-counts" && m.name == "dense_cylinder35k") continue;  // not representable with u16 counts
            fs::path dir = out / v.id;
            fs::create_directories(dir);
            for (const auto& [name, bytes] : v.write(m)) {
                std::ofstream(dir / name, std::ios::binary).write(reinterpret_cast<const char*>(bytes.data()), std::streamsize(bytes.size()));
                ++n;
            }
        }
    std::printf("wrote %d files to %s\n", n, out.string().c_str());
    return 0;
}

// corpus: every file with a supported extension must decode with no warnings, unless
// expectations.tsv (found next to a scanned directory) says otherwise. Conformance-negative
// suites (paths containing /invalid/ or MUSTFAIL) are reported separately: a viewer may
// accept a non-conformant file, so those counts are informational.
static std::map<std::string, std::pair<std::string, std::string>> load_expectations(const fs::path& dir) {
    std::map<std::string, std::pair<std::string, std::string>> out;
    std::ifstream f(dir / "expectations.tsv");
    std::string line;
    while (std::getline(f, line)) {
        if (line.empty() || line[0] == '#') continue;
        auto t1 = line.find('\t'), t2 = line.find('\t', t1 + 1);
        if (t1 == std::string::npos || t2 == std::string::npos) continue;
        out[(dir / line.substr(0, t1)).lexically_normal().string()] = {line.substr(t1 + 1, t2 - t1 - 1), line.substr(t2 + 1)};
    }
    return out;
}

static int cmd_corpus(int argc, char** argv) {
    std::set<std::string> exts;
    for (const Decoder* d : decoders())
        for (auto e : d->info().extensions) exts.insert(std::string(e));
    std::vector<fs::path> files;
    std::map<std::string, std::pair<std::string, std::string>> expect;
    cadtools::set_document_roots({argv + 2, argv + argc});
    for (int i = 2; i < argc; ++i) {
        for (auto& [k, v] : load_expectations(argv[i])) expect[k] = v;
        for (auto it = fs::recursive_directory_iterator(argv[i], fs::directory_options::skip_permission_denied); it != fs::recursive_directory_iterator(); ++it) {
            if (it->is_directory() && it->path().filename() == "_redundant") { it.disable_recursion_pending(); continue; }  // samples/_redundant: files moved by tools/sample_prune.py
            if (!it->is_regular_file()) continue;
            std::string e = it->path().extension().string();
            if (e.empty()) continue;
            e = e.substr(1);
            std::transform(e.begin(), e.end(), e.begin(), ::tolower);
            if (exts.count(e)) files.push_back(it->path().lexically_normal());
        }
    }
    std::sort(files.begin(), files.end());
    struct Tally { int clean = 0, warned = 0, failed = 0, rejected_as_expected = 0, negative_rejected = 0, negative_accepted = 0, internal = 0; double ms = 0; std::uintmax_t bytes = 0; };
    std::map<std::string, Tally> by_ext;
    int unexpected = 0;
    std::set<std::string> seen_expect;
    for (const auto& p : files) {
        std::string e = p.extension().string().substr(1);
        std::transform(e.begin(), e.end(), e.begin(), ::tolower);
        const std::string ps = p.string();
        const bool negative = ps.find("/invalid/") != std::string::npos || ps.find("MUSTFAIL") != std::string::npos;
        auto ex = expect.find(ps);
        const std::string want = ex == expect.end() ? "" : ex->second.first;
        if (ex != expect.end()) seen_expect.insert(ps);
        Outcome o = run(p);
        Tally& t = by_ext[e];
        t.ms += o.ms;
        t.bytes += fs::file_size(p);
        if (o.error.rfind("INTERNAL", 0) == 0) { ++t.internal; ++unexpected; std::printf("INTERNAL %s: %s\n", ps.c_str(), o.error.c_str()); continue; }
        if (negative && want.empty()) { o.ok ? ++t.negative_accepted : ++t.negative_rejected; continue; }
        if (want == "reject") {
            if (o.ok) { ++unexpected; ++t.failed; std::printf("ACCEPTED-BUT-INVALID %s (%s)\n", ps.c_str(), ex->second.second.c_str()); }
            else ++t.rejected_as_expected;
            continue;
        }
        if (want == "warn") {
            if (o.ok && o.warnings) ++t.rejected_as_expected;
            else { ++unexpected; ++t.failed; std::printf("EXPECTED-WARNING-MISSING %s\n", ps.c_str()); }
            continue;
        }
        if (!o.ok) { ++t.failed; ++unexpected; std::printf("FAIL %s: %s\n", ps.c_str(), o.error.c_str()); continue; }
        if (o.warnings) { ++t.warned; ++unexpected; std::printf("WARN %s: %s\n", ps.c_str(), o.first_warning.c_str()); continue; }
        ++t.clean;
    }
    for (auto& [k, v] : expect)
        if (!seen_expect.count(k)) { ++unexpected; std::printf("EXPECTATION-WITHOUT-FILE %s\n", k.c_str()); }
    std::printf("\n%-8s %6s %6s %6s %9s %10s %10s %8s %9s\n", "ext", "clean", "warn", "fail", "expected", "neg:reject", "neg:accept", "internal", "MB/s");
    Tally total;
    for (auto& [e, t] : by_ext) {
        std::printf("%-8s %6d %6d %6d %9d %10d %10d %8d %9.1f\n", e.c_str(), t.clean, t.warned, t.failed, t.rejected_as_expected, t.negative_rejected,
                    t.negative_accepted, t.internal, t.ms > 0 ? t.bytes / 1e6 / (t.ms / 1e3) : 0.0);
        total.clean += t.clean; total.warned += t.warned; total.failed += t.failed; total.rejected_as_expected += t.rejected_as_expected;
        total.negative_rejected += t.negative_rejected; total.negative_accepted += t.negative_accepted; total.internal += t.internal;
    }
    std::printf("%-8s %6d %6d %6d %9d %10d %10d %8d\n", "TOTAL", total.clean, total.warned, total.failed, total.rejected_as_expected, total.negative_rejected,
                total.negative_accepted, total.internal);
    std::printf("unexpected outcomes: %d\n", unexpected);
    return unexpected ? 1 : 0;
}

static int cmd_compare(int argc, char** argv) {
    if (argc < 5) return 2;
    const fs::path pa = argv[2], pb = argv[3];
    const double tol = std::atof(argv[4]);
    auto ba = read_file(pa), bb = read_file(pb);
    const Scene a = decode(ByteView(ba.data(), ba.size()), pa.filename().string(), options_for(pa));
    const Scene b = decode(ByteView(bb.data(), bb.size()), pb.filename().string(), options_for(pb));
    const MatchReport t = match_triangles(world_triangles(a), world_triangles(b), tol);
    const MatchReport p = match_points(world_points(a), world_points(b), tol);
    std::printf("{\"triangles\":[%zu,%zu],\"unmatched\":[%zu,%zu],\"max_dev\":%.6g,\"points\":[%zu,%zu],\"unmatched_points\":[%zu,%zu],"
                "\"max_dev_points\":%.6g,\"identical\":%s}\n",
                t.a, t.b, t.unmatched_a, t.unmatched_b, t.max_deviation, p.a, p.b, p.unmatched_a, p.unmatched_b, p.max_deviation,
                t.identical() && p.identical() ? "true" : "false");
    return t.identical() && p.identical() ? 0 : 1;
}

static int cmd_triangles(int argc, char** argv) {
    if (argc < 3) return 2;
    const fs::path p = argv[2];
    auto bytes = read_file(p);
    const Scene s = decode(ByteView(bytes.data(), bytes.size()), p.filename().string(), options_for(p));
    for (const auto& t : world_triangles(s))
        std::printf("%.6g %.6g %.6g | %.6g %.6g %.6g | %.6g %.6g %.6g\n", t[0], t[1], t[2], t[3], t[4], t[5], t[6], t[7], t[8]);
    return 0;
}

// ---- viewmesh: the web viewer's mesh file with the instance tree ---------------------------------------------------
static void json_str(std::string& o, const std::string& s) {
    o += '"';
    for (unsigned char c : s) {
        if (c == '"' || c == '\\') { o += '\\'; o += char(c); }
        else if (c < 0x20) { char b[8]; std::snprintf(b, sizeof b, "\\u%04x", c); o += b; }
        else o += char(c);
    }
    o += '"';
}

// cadcli viewmesh FILE OUT.mesh: the world triangles of every mesh instance (positions f32, one face id per source face
// group, or per instance without groups), the first block of the viewer's mesh file (brep/src/mesh_file.rs), then a "TREE"
// section holding JSON: {"nodes": {name, kids, inst}, "instances": [{name, tri: [first, count], face: [first, count]}],
// "warnings": [...], "format": ...}. Linked files (CATProduct -> CATPart) are read from the directory of FILE.
static int cmd_viewmesh(int argc, char** argv) {
    if (argc < 4) return 2;
    const fs::path p = argv[2];
    auto bytes = read_file(p);
    if (bytes.empty()) { std::fprintf(stderr, "cannot read %s\n", p.string().c_str()); return 1; }
    Scene s;
    try { s = decode(ByteView(bytes.data(), bytes.size()), p.filename().string(), options_for(p)); }
    catch (const std::exception& e) { std::fprintf(stderr, "decode failed: %s\n", e.what()); return 1; }
    std::vector<float> pos;
    std::vector<std::uint32_t> tri, face;
    std::string inst = "[", nodes;
    std::uint32_t next_face = 0, n_inst = 0;
    auto bake = [&](const Node& n, const Matrix4& world) -> int {
        std::uint32_t t0 = std::uint32_t(tri.size() / 3), f0 = next_face;
        const bool flip = mirrors(world);
        for (auto mi : n.meshes) {
            const Mesh& m = s.meshes.at(mi);
            if (m.topology != Topology::Triangles) continue;
            const std::uint32_t v0 = std::uint32_t(pos.size() / 3);
            for (std::size_t v = 0; v < m.vertex_count(); ++v) {
                const auto w = apply(world, &m.positions[v * 3]);
                pos.insert(pos.end(), {float(w[0]), float(w[1]), float(w[2])});
            }
            // one id per source face group; triangles outside any group share the mesh's id
            std::vector<std::uint32_t> gid(m.triangle_count(), 0);
            std::uint32_t ng = 1;
            for (const auto& g : m.groups) { for (std::uint32_t t = g.first; t < g.first + g.count && t < gid.size(); ++t) gid[t] = ng; ++ng; }
            for (std::size_t t = 0; t < m.triangle_count(); ++t) {
                const std::uint32_t* ix = &m.indices[t * 3];
                tri.insert(tri.end(), {v0 + ix[0], v0 + ix[flip ? 2 : 1], v0 + ix[flip ? 1 : 2]});
                face.push_back(f0 + gid[t]);
            }
            next_face += ng;
        }
        const std::uint32_t nt = std::uint32_t(tri.size() / 3) - t0;
        if (nt == 0) return -1;
        if (n_inst) inst += ',';
        inst += "{\"name\":"; json_str(inst, n.name);
        inst += ",\"tri\":[" + std::to_string(t0) + "," + std::to_string(nt) + "],\"face\":[" + std::to_string(f0) + "," + std::to_string(next_face - f0) + "]}";
        return int(n_inst++);
    };
    // the tree with the world transforms composed on the way down
    std::function<void(std::uint32_t, const Matrix4&, std::string&, int)> walk = [&](std::uint32_t ni, const Matrix4& parent, std::string& out, int depth) {
        if (depth > 512) throw std::runtime_error("scene tree deeper than 512");
        const Node& n = s.nodes.at(ni);
        const Matrix4 world = multiply(parent, n.transform);
        const int id = bake(n, world);
        out += "{\"name\":"; json_str(out, n.name);
        out += ",\"inst\":" + std::to_string(id) + ",\"kids\":[";
        for (std::size_t k = 0; k < n.children.size(); ++k) { if (k) out += ','; walk(n.children[k], world, out, depth + 1); }
        out += "]}";
    };
    try {
        if (s.nodes.empty()) s.make_flat_root("root");
        walk(0, kIdentity, nodes, 0);
    } catch (const std::exception& e) { std::fprintf(stderr, "scene error: %s\n", e.what()); return 1; }
    inst += ']';
    std::string tree = "{\"format\":"; json_str(tree, s.format);
    tree += ",\"unit_to_mm\":" + std::to_string(s.unit_to_mm) + ",\"warnings\":[";
    for (std::size_t i = 0; i < s.warnings.size(); ++i) { if (i) tree += ','; json_str(tree, s.warnings[i]); }
    tree += "],\"nodes\":" + nodes + ",\"instances\":" + inst + "}";
    std::ofstream o(argv[3], std::ios::binary);
    auto u32 = [&](std::uint32_t v) { o.write(reinterpret_cast<const char*>(&v), 4); };
    u32(std::uint32_t(pos.size() / 3)); u32(std::uint32_t(tri.size() / 3));
    o.write(reinterpret_cast<const char*>(pos.data()), std::streamsize(pos.size() * 4));
    o.write(reinterpret_cast<const char*>(tri.data()), std::streamsize(tri.size() * 4));
    o.write(reinterpret_cast<const char*>(face.data()), std::streamsize(face.size() * 4));
    o.write("TREE", 4); u32(std::uint32_t(tree.size())); o.write(tree.data(), std::streamsize(tree.size()));
    std::printf("{\"triangles\":%zu,\"instances\":%u,\"warnings\":%zu}\n", tri.size() / 3, n_inst, s.warnings.size());
    return o ? 0 : 1;
}

static int cmd_ply(int argc, char** argv) {
    if (argc < 4) return 2;
    const fs::path p = argv[2];
    auto bytes = read_file(p);
    const Scene s = decode(ByteView(bytes.data(), bytes.size()), p.filename().string(), options_for(p));
    std::vector<float> xyz;
    std::vector<std::uint8_t> rgb;
    for_each_node(s, [&](const Node& n, const Matrix4& world) {
        for (auto mi : n.meshes) {
            const Mesh& m = s.meshes.at(mi);
            if (m.topology != Topology::Triangles) continue;
            for (std::size_t t = 0; t < m.triangle_count(); ++t) {
                Color c = m.color;
                for (const auto& g : m.groups)
                    if (t >= g.first && t < g.first + g.count) c = g.color;
                for (int k = 0; k < 3; ++k) {
                    const auto w = apply(world, &m.positions[std::size_t(m.indices[t * 3 + std::size_t(k)]) * 3]);
                    xyz.insert(xyz.end(), {float(w[0]), float(w[1]), float(w[2])});
                }
                rgb.insert(rgb.end(), {c.r, c.g, c.b, c.a});
            }
        }
    });
    const std::size_t nt = rgb.size() / 4;
    std::ofstream o(argv[3], std::ios::binary);
    o << "ply\nformat binary_little_endian 1.0\nelement vertex " << nt * 3 << "\nproperty float x\nproperty float y\nproperty float z\n"
      << "element face " << nt << "\nproperty list uchar int vertex_indices\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nproperty uchar alpha\nend_header\n";
    o.write(reinterpret_cast<const char*>(xyz.data()), std::streamsize(xyz.size() * 4));
    for (std::size_t t = 0; t < nt; ++t) {
        const std::uint8_t three = 3;
        o.write(reinterpret_cast<const char*>(&three), 1);
        const std::int32_t idx[3] = {std::int32_t(t * 3), std::int32_t(t * 3 + 1), std::int32_t(t * 3 + 2)};
        o.write(reinterpret_cast<const char*>(idx), 12);
        o.write(reinterpret_cast<const char*>(&rgb[t * 4]), 4);
    }
    std::printf("%zu triangles -> %s\n", nt, argv[3]);
    return 0;
}

// svg: orthographic top view of the world-space scene (triangles filled, polylines stroked,
// points as dots) on a dark background, `px` wide.
static int cmd_svg(int argc, char** argv) {
    if (argc < 4) return 2;
    const fs::path path = argv[2];
    const double px = argc > 4 ? std::atof(argv[4]) : 900;
    auto bytes = read_file(path);
    const Scene s = decode(ByteView(bytes.data(), bytes.size()), path.filename().string(), options_for(path));
    struct Shape { int kind; std::vector<double> xy; Color c; };  // 0 triangle, 1 polyline, 2 point
    std::vector<Shape> shapes;
    double lo[2] = {1e300, 1e300}, hi[2] = {-1e300, -1e300};
    auto xy = [](const Matrix4& w, const float* v) { const auto p = apply(w, v); return std::array<double, 2>{p[0], p[1]}; };
    for_each_node(s, [&](const Node& n, const Matrix4& world) {
        for (auto mi : n.meshes) {
            const Mesh& m = s.meshes.at(mi);
            if (m.topology == Topology::Points) {
                for (std::size_t i = 0; i < m.vertex_count(); ++i) {
                    const auto p = xy(world, &m.positions[3 * i]);
                    Shape sh{2, {p[0], p[1]}, m.color};
                    if (m.colors.size() >= 4 * (i + 1)) sh.c = {m.colors[4 * i], m.colors[4 * i + 1], m.colors[4 * i + 2], m.colors[4 * i + 3]};
                    shapes.push_back(sh);
                }
                continue;
            }
            for (std::size_t t = 0; t < m.triangle_count(); ++t) {
                Shape sh{0, {}, m.color};
                for (const auto& g : m.groups)
                    if (t >= g.first && t < g.first + g.count) sh.c = g.color;
                for (int k = 0; k < 3; ++k) {
                    const auto p = xy(world, &m.positions[3 * std::size_t(m.indices[3 * t + std::size_t(k)])]);
                    sh.xy.insert(sh.xy.end(), {p[0], p[1]});
                }
                shapes.push_back(std::move(sh));
            }
        }
        for (auto pi : n.polylines) {
            const Polyline& pl = s.polylines.at(pi);
            Shape sh{1, {}, pl.color};
            for (std::size_t i = 0; i + 2 < pl.points.size(); i += 3) {
                const auto p = xy(world, &pl.points[i]);
                sh.xy.insert(sh.xy.end(), {p[0], p[1]});
            }
            shapes.push_back(std::move(sh));
        }
    });
    for (const auto& sh : shapes)
        for (std::size_t i = 0; i + 1 < sh.xy.size(); i += 2) {
            lo[0] = std::min(lo[0], sh.xy[i]); hi[0] = std::max(hi[0], sh.xy[i]);
            lo[1] = std::min(lo[1], sh.xy[i + 1]); hi[1] = std::max(hi[1], sh.xy[i + 1]);
        }
    if (shapes.empty()) { lo[0] = lo[1] = 0; hi[0] = hi[1] = 1; }
    const double w = std::max(hi[0] - lo[0], 1e-9), h = std::max(hi[1] - lo[1], 1e-9);
    const double scale = (px - 20) / std::max(w, h);
    const double W = w * scale + 20, H = h * scale + 20;
    auto X = [&](double x) { return 10 + (x - lo[0]) * scale; };
    auto Y = [&](double y) { return H - 10 - (y - lo[1]) * scale; };
    auto rgb = [](Color c) { char b[32]; std::snprintf(b, sizeof b, "rgb(%d,%d,%d)", c.r, c.g, c.b); return std::string(b); };
    std::ofstream o(argv[3]);
    o << "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"" << W << "\" height=\"" << H << "\" viewBox=\"0 0 " << W << " " << H << "\">\n";
    o << "<rect width=\"100%\" height=\"100%\" fill=\"rgb(33,40,48)\"/>\n";
    char buf[64];
    for (const auto& sh : shapes) {
        if (sh.kind == 2) {
            o << "<circle cx=\"" << X(sh.xy[0]) << "\" cy=\"" << Y(sh.xy[1]) << "\" r=\"1.5\" fill=\"" << rgb(sh.c) << "\"/>\n";
            continue;
        }
        o << (sh.kind == 0 ? "<polygon" : "<polyline") << " points=\"";
        for (std::size_t i = 0; i + 1 < sh.xy.size(); i += 2) {
            std::snprintf(buf, sizeof buf, "%.2f,%.2f ", X(sh.xy[i]), Y(sh.xy[i + 1]));
            o << buf;
        }
        if (sh.kind == 0) o << "\" fill=\"" << rgb(sh.c) << "\" fill-opacity=\"" << sh.c.a / 255.0 << "\" stroke=\"none\"/>\n";
        else o << "\" fill=\"none\" stroke=\"" << rgb(sh.c) << "\" stroke-width=\"0.8\"/>\n";
    }
    o << "</svg>\n";
    std::printf("%zu shapes, %zu warnings -> %s\n", shapes.size(), s.warnings.size(), argv[3]);
    return 0;
}

// dxfcheck: the decoded drawing's world bounding box against AutoCAD's own extents ($EXTMIN /
// $EXTMAX). MATCH: equal; INSIDE: within them (expected when content such as text is not drawn);
// OUTSIDE: geometry beyond what AutoCAD computed (misplaced or extra geometry).
static int cmd_dxfcheck(int argc, char** argv) {
    bool verbose = false;
    int outside = 0, match = 0, inside = 0, skipped = 0, unreliable = 0;
    for (int i = 2; i < argc; ++i) {
        if (std::string(argv[i]) == "-v") { verbose = true; continue; }  // also print both boxes
        const fs::path p = argv[i];
        const auto bytes = read_file(p);
        const ByteView v(bytes.data(), bytes.size());
        formats::autocad::Document doc;
        formats::autocad::GroupStream gs;
        Scene s;
        try {
            gs = formats::autocad::read_groups(v);
            doc = formats::autocad::parse_document(gs);
            s = decode(v, p.filename().string(), options_for(p));
        } catch (const std::exception&) { ++skipped; continue; }
        if (!doc.has_extents) { ++skipped; continue; }
        // Are the stored extents those of the file's own geometry? Exact extents of the simplest
        // model-space entities (LINE, POINT, CIRCLE, ARC without an extrusion direction), from their
        // groups alone: if these reach outside, the writer did not compute the extents.
        double alo[3] = {1e300, 1e300, 1e300}, ahi[3] = {-1e300, -1e300, -1e300};
        auto agrow = [&](double x, double y, double z) {
            const double w[3] = {x, y, z};
            for (int k = 0; k < 3; ++k) { alo[k] = std::min(alo[k], w[k]); ahi[k] = std::max(ahi[k], w[k]); }
        };
        bool infinite = false;
        for (const auto& e : doc.entities) {
            if (e.integer(67) == 1) continue;
            if (e.type == "RAY" || e.type == "XLINE") { infinite = true; continue; }
            if (e.num(39) != 0) continue;  // thickness: an extruded body
            const bool tilted = e.has(210) && !(e.num(210) == 0 && e.num(220) == 0 && e.num(230, 1) == 1);
            if (tilted && e.type == "CIRCLE") {
                // centre in the object coordinate system (DXF arbitrary axis algorithm), then the exact
                // box of a circle with unit normal n: centre +- r sqrt(1 - n_k^2)
                const formats::autocad::Ocs o(e.point(210, {0, 0, 1}));
                const formats::autocad::Vec3 c = o.to_wcs(e.point(10)), n = o.az;
                const double r = e.num(40), nk[3] = {n.x, n.y, n.z}, ck[3] = {c.x, c.y, c.z};
                double lo3[3], hi3[3];
                for (int k = 0; k < 3; ++k) {
                    const double h = r * std::sqrt(std::max(0.0, 1 - nk[k] * nk[k]));
                    lo3[k] = ck[k] - h;
                    hi3[k] = ck[k] + h;
                }
                agrow(lo3[0], lo3[1], lo3[2]);
                agrow(hi3[0], hi3[1], hi3[2]);
                continue;
            }
            if (tilted && e.type != "LINE" && e.type != "POINT") continue;  // LINE / POINT are in world coordinates anyway
            if (e.type == "LINE") { agrow(e.num(10), e.num(20), e.num(30)); agrow(e.num(11), e.num(21), e.num(31)); }
            else if (e.type == "POINT") agrow(e.num(10), e.num(20), e.num(30));
            else if (e.type == "CIRCLE" || e.type == "ARC") {
                const double cx = e.num(10), cy = e.num(20), cz = e.num(30), r = e.num(40);
                const double pi = 3.14159265358979323846;
                double a0 = e.type == "ARC" ? e.num(50) : 0, a1 = e.type == "ARC" ? e.num(51) : 360;
                if (e.type == "ARC") {
                    a0 = std::fmod(std::fmod(a0, 360) + 360, 360);
                    a1 = std::fmod(std::fmod(a1, 360) + 360, 360);
                    if (a1 <= a0) a1 += 360;
                }
                agrow(cx + r * std::cos(a0 * pi / 180), cy + r * std::sin(a0 * pi / 180), cz);
                agrow(cx + r * std::cos(a1 * pi / 180), cy + r * std::sin(a1 * pi / 180), cz);
                for (int q = 0; q < 8; ++q) {  // quadrant points inside the sweep
                    const double a = q * 90.0;
                    if (a >= a0 && a <= a1) agrow(cx + r * std::cos(a * pi / 180), cy + r * std::sin(a * pi / 180), cz);
                }
            }
        }
        double lo[3] = {1e300, 1e300, 1e300}, hi[3] = {-1e300, -1e300, -1e300};
        auto grow = [&](const std::array<double, 3>& w) { for (int k = 0; k < 3; ++k) { lo[k] = std::min(lo[k], w[k]); hi[k] = std::max(hi[k], w[k]); } };
        for_each_node(s, [&](const Node& n, const Matrix4& world) {
            for (auto mi : n.meshes) {
                const Mesh& m = s.meshes[mi];
                for (std::size_t k = 0; k + 2 < m.positions.size(); k += 3) grow(apply(world, &m.positions[k]));
            }
            for (auto pi : n.polylines) {
                const Polyline& pl = s.polylines[pi];
                for (std::size_t k = 0; k + 2 < pl.points.size(); k += 3) grow(apply(world, &pl.points[k]));
            }
        });
        const double e_lo[3] = {doc.extmin.x, doc.extmin.y, doc.extmin.z}, e_hi[3] = {doc.extmax.x, doc.extmax.y, doc.extmax.z};
        if (lo[0] > hi[0]) { std::printf("EMPTY    %s (extents set, nothing drawn; %zu warnings)\n", p.string().c_str(), s.warnings.size()); ++inside; continue; }
        double diag = 0;
        for (int k = 0; k < 3; ++k) diag = std::max(diag, e_hi[k] - e_lo[k]);
        const double tol = 5e-4 * std::max(diag, 1.0);  // AutoCAD's own curve extents are approximate (~1e-4)
        double out = 0, gap = 0;  // largest overshoot beyond, and largest shortfall within, the extents
        const int axes = doc.extents_z ? 3 : 2;  // R10 and older store extents without z
        for (int k = 0; k < axes; ++k) {
            out = std::max({out, e_lo[k] - lo[k], hi[k] - e_hi[k]});
            gap = std::max({gap, lo[k] - e_lo[k], e_hi[k] - hi[k]});
        }
        double aout = 0;
        if (alo[0] <= ahi[0])
            for (int k = 0; k < (doc.extents_z ? 3 : 2); ++k) aout = std::max({aout, e_lo[k] - alo[k], ahi[k] - e_hi[k]});
        if (aout > tol) {
            std::printf("UNRELIABLE %s  (stored extents exclude the file's own lines/arcs by %.4g: not computed by the writer)\n", p.string().c_str(), aout);
            ++unreliable;
            continue;
        }
        if (infinite && out > tol) {
            std::printf("INFINITE %s  (RAY/XLINE drawn as segments; not in AutoCAD's extents)\n", p.string().c_str());
            ++skipped;
            continue;
        }
        const char* verdict = out > tol ? "OUTSIDE" : gap > tol ? "INSIDE " : "MATCH  ";
        (out > tol ? outside : gap > tol ? inside : match)++;
        std::printf("%s %s  over %.4g  under %.4g  (extents size %.4g; %zu warnings)\n", verdict, p.string().c_str(), out, gap, diag, s.warnings.size());
        if (verbose)
            std::printf("    decoded  x %.6g..%.6g  y %.6g..%.6g  z %.6g..%.6g\n    extents  x %.6g..%.6g  y %.6g..%.6g  z %.6g..%.6g\n", lo[0], hi[0], lo[1], hi[1],
                        lo[2], hi[2], e_lo[0], e_hi[0], e_lo[1], e_hi[1], e_lo[2], e_hi[2]);
    }
    std::printf("\nMATCH %d  INSIDE %d  OUTSIDE %d  UNRELIABLE extents %d  skipped %d (no extents / not decodable / infinite lines)\n", match, inside, outside, unreliable, skipped);
    return outside ? 1 : 0;
}

// cadcli hash FILE...: the baseline key (content hash and size) of each file.
static int cmd_hash(int argc, char** argv) {
    for (int i = 2; i < argc; ++i) std::printf("%s\t%s\n", cadtools::content_key(read_file(argv[i])).c_str(), argv[i]);
    return 0;
}


// cadcli scenehash [--threads N] FILE...: hash of each decoded scene and its warning count (WASM must print the same).
static int cmd_scenehash(int argc, char** argv) {
    int rc = 0;
    unsigned threads = 0;  // --threads N: WASM decodes on one thread; compare against --threads 1
    for (int i = 2; i < argc; ++i) {
        if (std::string_view(argv[i]) == "--threads" && i + 1 < argc) { threads = unsigned(std::stoul(argv[++i])); continue; }
        const fs::path p = argv[i];
        auto bytes = read_file(p);
        try {
            Scene s = decode(ByteView(bytes.data(), bytes.size()), p.filename().string(), options_for(p, threads));
            std::printf("%016llx\t%zu\t%s\n", static_cast<unsigned long long>(scene_hash(s)), s.warnings.size(), argv[i]);
        } catch (const std::exception& e) {
            std::printf("error\t%s\t%s\n", e.what(), argv[i]);
            rc = 1;
        }
    }
    return rc;
}

// Scene node tree: names, children, meshes, polylines, non-identity transforms.
static int cmd_tree(int argc, char** argv) {
    if (argc < 3) return 2;
    const fs::path p = argv[2];
    auto bytes = read_file(p);
    try {
        Scene s = decode(ByteView(bytes.data(), bytes.size()), p.filename().string(), options_for(p));
        std::vector<bool> on_path(s.nodes.size(), false);
        auto walk = [&](auto&& self, std::uint32_t n, int depth) -> void {
            const Node& node = s.nodes[n];
            std::printf("%*s[%u] %s", depth * 2, "", n, node.name.c_str());
            if (!node.meshes.empty()) {
                std::size_t tris = 0;
                for (auto m : node.meshes) tris += s.meshes[m].triangle_count();
                std::printf("  meshes %zu (%zu triangles)", node.meshes.size(), tris);
            }
            if (!node.polylines.empty()) std::printf("  polylines %zu", node.polylines.size());
            if (node.transform != kIdentity) std::printf("  t=(%g %g %g)", node.transform[12], node.transform[13], node.transform[14]);
            std::printf("\n");
            for (const auto& [k, v] : node.properties) std::printf("%*s  %s = %s\n", depth * 2, "", k.c_str(), v.c_str());
            if (on_path[n]) { std::printf("%*s(cycle)\n", depth * 2 + 2, ""); return; }
            on_path[n] = true;
            for (auto c : node.children) self(self, c, depth + 1);
            on_path[n] = false;
        };
        walk(walk, 0, 0);
        for (const auto& w : s.warnings) std::printf("warning: %s\n", w.c_str());
        for (const auto& w : s.notes) std::printf("note: %s\n", w.c_str());
    } catch (const DecodeError& e) {
        std::printf("error: %s\n", e.what());
        return 1;
    }
    return 0;
}

// CATIA object streams: every object with its class, name, attributes, relation header and relations.
// Streams of a CATIA store: name, size, segment count and the first bytes.
static int cmd_streams(int argc, char** argv) {
    if (argc < 3) return 2;
    auto bytes = read_file(argv[2]);
    const ByteView f(bytes.data(), bytes.size());
    try {
        const auto store = formats::catia::read_store(f);
        std::printf("V5_CFV%d, %zu streams\n", store.version, store.streams.size());
        for (const auto& st : store.streams) {
            const auto data = formats::catia::read_stream(f, store, st);
            std::string head;
            char hx[4];
            for (std::size_t i = 0; i < std::min<std::size_t>(24, data.size()); ++i) { std::snprintf(hx, sizeof hx, "%02x ", data[i]); head += hx; }
            std::printf("  %-32s id %u size %u segs %zu | %s\n", st.name.c_str(), st.id, st.size, st.segments.size(), head.c_str());
        }
    } catch (const std::exception& e) {
        std::fprintf(stderr, "%s\n", e.what());
        return 1;
    }
    return 0;
}

// A V5_CFV2 store read back from its own catalog: every entry (names with control characters too), its times, flags and
// data, and the layout fields; `placed` lists (first segment offset, id) of the file, `used` the bytes of all segments.
struct V5Read {
    enc::v5_store::Layout lay;
    std::vector<enc::v5_store::Entry> e;
    std::vector<std::pair<std::uint32_t, std::uint32_t>> placed;
    std::uint64_t used = 0;
    std::uint32_t catalog_bytes = 0;
    bool fragmented = false;  // a stream in several segments: rewritten in place by later saves
};
static V5Read read_v5(const std::vector<std::uint8_t>& bytes) {
    namespace vs = enc::v5_store;
    auto u32 = [](const std::uint8_t* p) { return std::uint32_t(p[0]) << 24 | std::uint32_t(p[1]) << 16 | std::uint32_t(p[2]) << 8 | p[3]; };
    auto u16 = [](const std::uint8_t* p) { return std::uint16_t(p[0] << 8 | p[1]); };
    V5Read out;
    auto& lay = out.lay;
    auto& e = out.e;
    auto& placed = out.placed;
    auto& used = out.used;
    auto& fragmented = out.fragmented;
    const std::uint8_t* f = bytes.data();
    if (bytes.size() < 64 || std::memcmp(f, "V5_CFV2", 8) != 0) throw std::runtime_error("not V5_CFV2");
    const std::uint32_t off = u32(f + 8), len = u32(f + 12);
    if (std::uint64_t(off) + len > bytes.size()) throw std::runtime_error("catalog outside the file");
    const std::uint8_t* c = f + off;
    lay.order = vs::Layout::Order::ById;
    lay.field21 = u16(c + 21);
    lay.catalog_offset_less = off - u32(c + 27);
    lay.mark = f[0x3b];
    if (len >= 12 && std::memcmp(c + len - 8, "CB__END", 7) != 0) lay.catalog_align = 1024;
    std::size_t p = 64;
    p += std::uint64_t(u32(c + p)) + 8;  // the nameless record of id 1, the gap
    auto need = [&](std::uint64_t end) {
        if (end > len) throw std::runtime_error("catalog entry past the catalog");
    };
    need(68);
    while (p + 12 <= len && std::memcmp(c + p + 4, "CB__END", 7) != 0) {
        need(p + 80);
        vs::Entry x;
        x.parent = u32(c + p);
        const std::uint8_t* body = c + p + 4;
        x.kind = std::uint16_t(u32(body));
        for (int k = 0; k < 3; ++k) x.times[k] = u32(body + 12 + 8 * k) | std::uint64_t(u32(body + 16 + 8 * k)) << 32;
        x.flags = u32(body + 36);
        const std::uint32_t nl = u32(c + p + 76);
        for (std::uint32_t i = 0; i + 2 < nl; i += 2) x.name += char(c[p + 80 + i + 1]);
        need(std::uint64_t(p) + 80 + nl + 30);
        const std::size_t r = p + 80 + nl;
        x.id = u32(c + r + 4);
        const std::uint32_t rl = u32(c + r);
        need(std::uint64_t(r) + rl);
        if (rl < 30) throw std::runtime_error("short catalog record");
        // segment table closing the record: u32 count before count x 20 bytes is located from the record's size
        const std::uint32_t size = u32(c + r + 14);
        for (std::uint32_t n = 0; 26 + 4 + 20 * std::uint64_t(n) <= rl; ++n) {
            const std::uint8_t* t = c + r + rl - 4 - 20 * std::size_t(n);
            if (u32(t) != n) continue;
            std::uint64_t sum = 0;
            for (std::uint32_t k = 0; k < n; ++k) sum += u32(t + 4 + 20 * k + 4);
            if (sum != size) continue;
            if (n) placed.push_back({u32(t + 4), x.id});
            x.stored = n > 0;
            if (n > 1) fragmented = true;
            if (n && u32(t + 4 + 16)) lay.numbered_segments = true;
            used += sum;
            // segments in logical order (ordinals 1..n in older files, 0 and in order in newer ones)
            std::vector<std::pair<std::uint32_t, std::uint32_t>> seg;  // (logical, k)
            for (std::uint32_t k = 0; k < n; ++k) seg.push_back({u32(t + 4 + 20 * k + 12), k});
            std::sort(seg.begin(), seg.end());
            if (x.kind == 2)
                for (const auto& q : seg) {
                    const std::uint8_t* g = t + 4 + 20 * q.second;
                    if (std::uint64_t(u32(g)) + u32(g + 4) > bytes.size()) throw std::runtime_error("segment outside the file");
                    x.own.insert(x.own.end(), f + u32(g), f + u32(g) + u32(g + 4));
                }
            break;
        }
        if (std::getenv("RESTORE_DEBUG")) std::printf("  id %u parent %u kind %u flags %x %s\n", x.id, x.parent, x.kind, x.flags, x.name.c_str());
        e.push_back(std::move(x));
        p = r + rl;
    }
    for (std::size_t i = 0; i < e.size(); ++i)
        if (e[i].id != i + 2 || e[i].parent >= e[i].id || (i && e[i].parent < 2))
            throw std::runtime_error("ids not consecutive from 2, or a parent after its child");
    out.catalog_bytes = len;
    return out;
}

// restore V5_CFV2_FILE...: rewrites each store from its own catalog (parents, names, times, flags, catalog fields 21 and
// 27) and its streams with encode/v5_store in id order (CATPart layout), and compares with the file byte for byte; a
// file with free space between its segments (left by earlier saves) is compared by the order of its data instead, and
// one whose ids are not in depth-first order, with a stream in several segments, or with entries without flag 0x10
// (all left by later, partial saves) is counted apart when it differs.
static int cmd_restore(int argc, char** argv) {
    namespace vs = enc::v5_store;
    int same = 0, deferred = 0, gapped = 0, resaved = 0, differ = 0, failed = 0;
    for (int a = 2; a < argc; ++a) {
        const auto bytes = read_file(argv[a]);
        try {
            auto r = read_v5(bytes);
            auto& lay = r.lay;
            auto& e = r.e;
            const auto& placed0 = r.placed;
            auto placed = placed0;
            const std::uint64_t used = r.used;
            const std::uint32_t len = r.catalog_bytes;
            const bool fragmented = r.fragmented;
            // a complete save marks every entry with 0x10 (entries without it were kept from an earlier save)
            bool complete = true;
            for (const auto& x : e) complete = complete && (x.flags & 0x10);
            // ids in depth-first order: every entry's parent is the previous entry or one of its ancestors
            bool depth_first = true;
            for (std::size_t i = 1; depth_first && i < e.size(); ++i) {
                std::uint32_t up = e[i - 1].kind == 1 ? e[i - 1].id : e[i - 1].parent;
                while (up && up != e[i].parent) up = e[up - 2].parent;
                depth_first = up != 0;
            }
            auto out = vs::write(lay, e, "CATPart");
            if (!bytes_equal(out, bytes)) {
                lay.defer_top_lists = true;
                auto late = vs::write(lay, e, "CATPart");
                if (bytes_equal(late, bytes)) ++deferred;
                else lay.defer_top_lists = false;
                if (bytes_equal(late, bytes)) out = std::move(late);
                else out = vs::write(lay, e, "CATPart");  // offsets of e back to the plain order for the report
            }
            std::sort(placed.begin(), placed.end());
            std::vector<std::pair<std::uint32_t, std::uint32_t>> mine;
            for (const auto& x : e)
                if (x.stored) mine.push_back({x.offset, x.id});
            std::sort(mine.begin(), mine.end());
            bool order = placed.size() == mine.size();
            for (std::size_t i = 0; order && i < mine.size(); ++i) order = placed[i].second == mine[i].second;
            const bool gaps = 0x40 + used + len != bytes.size();
            if (const char* o = std::getenv("RESTORE_OUT")) std::ofstream(o, std::ios::binary).write(reinterpret_cast<const char*>(out.data()), std::streamsize(out.size()));
            if (bytes_equal(out, bytes)) ++same;
            else if (gaps && order) ++gapped;
            else if (!depth_first || fragmented || !complete) ++resaved;
            else {
                if (!order) {
                    std::printf("order differs %s\n  file:", argv[a]);
                    for (const auto& q : placed) std::printf(" %u", q.second);
                    std::printf("\n  ours:");
                    for (const auto& q : mine) std::printf(" %u", q.second);
                    std::printf("\n");
                }
                std::size_t i = 0;
                while (i < out.size() && i < bytes.size() && out[i] == bytes[i]) ++i;
                std::printf("differ %s: sizes %zu %zu, first difference at %zu%s\n", argv[a], out.size(), bytes.size(), i, gaps ? ", free space" : "");
                ++differ;
            }
        } catch (const std::exception& ex) {
            std::printf("failed %s: %s\n", argv[a], ex.what());
            ++failed;
        }
    }
    std::printf("%d identical (%d with deferred top lists), %d with free space and the same data order, %d changed by later saves, %d differ, %d failed\n", same, deferred, gapped, resaved, differ, failed);
    return differ || failed ? 1 : 0;
}

// cgmswap IN.CATPart OUT.CATPart: an experiment for CATIA. Rewrites the part's CGMGeom stream in the varint (V5R19)
// dialect, record for record with the same ids, types, references and canonical payloads (compact streams through
// cgm_compact), and re-stores the file with its own layout; every other stream is kept.
static int cmd_cgmswap(int argc, char** argv) {
    if (argc < 4) return 2;
    namespace cg = formats::catia::cgm;
    try {
        const auto bytes = read_file(argv[2]);
        const ByteView file(bytes.data(), bytes.size());
        auto r = read_v5(bytes);
        const auto data = formats::catia::read_data_stream(file);
        if (!data) throw std::runtime_error("no Data stream");
        std::string name;
        std::array<std::uint32_t, 4> guid{};
        for (const auto& sec : data->sections) {
            if (sec.cls != "CGMGeom") continue;
            for (const auto& it : sec.items)
                if (it.tag == 3 && it.body.size >= 16) {
                    char b[64];
                    for (int k = 0; k < 4; ++k) guid[k] = load_be<std::uint32_t>(it.body.data + 4 * k);
                    std::snprintf(b, sizeof b, "Cont_%x_%x_%x_%x", guid[0], guid[1], guid[2], guid[3]);
                    name = b;
                }
        }
        if (name.empty()) throw std::runtime_error("no CGMGeom container");
        enc::v5_store::Entry* geom = nullptr;
        for (auto& x : r.e)
            if (x.name == name) geom = &x;
        if (!geom) throw std::runtime_error("no stream " + name);
        const auto old = geom->own;
        const cg::Stream st = cg::frame(ByteView(old.data(), old.size()));
        std::vector<enc::catpart::Record> out;
        auto add = [&](std::uint32_t id, const cg::Canonical& c) {
            enc::catpart::Record rec;
            rec.id = id;
            rec.type = c.type;
            rec.flags = c.type == 500 || c.type == 130 ? 0x13 : 0x03;
            rec.refs = c.refs;
            rec.payload.b = c.payload;
            out.push_back(std::move(rec));
        };
        if (st.dialect == cg::Dialect::Varint) throw std::runtime_error("already varint");
        const auto layout = cg::compact_layout(st);
        if (!layout) throw std::runtime_error("unknown compact layout");
        const auto recs = cg::canonical_records(st, *layout);
        for (std::size_t i = 0; i < recs.size(); ++i) {
            if (!recs[i].error.empty()) throw std::runtime_error("record " + std::to_string(st.records[i].id) + ": " + recs[i].error);
            add(st.records[i].id, recs[i].c);
        }
        enc::catpart::StreamOptions opt;
        opt.guid = guid;
        geom->own = enc::catpart::write_stream(out, opt);
        r.lay.defer_top_lists = true;
        const auto result = enc::v5_store::write(r.lay, r.e, "CATPart");
        std::ofstream(argv[3], std::ios::binary).write(reinterpret_cast<const char*>(result.data()), std::streamsize(result.size()));
        std::printf("%s: %zu records, CGM %zu -> %zu bytes, file %zu -> %zu bytes\n", argv[3], out.size(), old.size(), geom->own.size(), bytes.size(), result.size());
    } catch (const std::exception& ex) {
        std::fprintf(stderr, "cgmswap: %s\n", ex.what());
        return 1;
    }
    return 0;
}

// cgm FILE [OUT.cgmir]: the CGMGeom stream's dialect, records, decoded B-rep and left-out faces;
// writes the flat IR when OUT is given.
// JSON string contents: quotes and backslashes become single quotes.
static std::string json_text(std::string s) {
    for (char& c : s) if (c == '"' || c == '\\') c = '\'';
    return s;
}
static void print_hex(ByteView b) {
    static const char* hex = "0123456789abcdef";
    for (std::size_t j = 0; j < b.size; ++j) std::printf("%c%c", hex[b[j] >> 4], hex[b[j] & 15]);
}

// cgm CATPART [OUT.cgmir]: decode summary as one JSON line; the IR to OUT (refused unless OUT is new or already a CGMIR file).
static int cmd_cgm(int argc, char** argv) {
    if (argc < 3) return 2;
    // One part and at most one output: a list of parts (e.g. from xargs) would make the second part the output.
    if (argc > 4) { std::fprintf(stderr, "cgm: one PART and an optional OUT.cgmir only\n"); return 2; }
    const char* out = argc > 3 ? argv[3] : nullptr;
    // The output may only replace an IR file: never a part, a product or any other data.
    if (out && fs::exists(out)) {
        char head[5] = {};
        std::ifstream(out, std::ios::binary).read(head, sizeof head);
        if (std::memcmp(head, "CGMIR", sizeof head) != 0) { std::fprintf(stderr, "cgm: %s exists and is not a CGMIR file; not overwritten\n", out); return 2; }
    }
    auto bytes = read_file(argv[2]);
    namespace cgm = formats::catia::cgm;
    cgm::DecodeOptions opt;
    try {
        const auto found = cgm::locate_stream(ByteView(bytes.data(), bytes.size()));
        const auto& st = found.data;
        if (!st) { std::printf("{\"file\":\"%s\",\"cgm\":false,\"error\":\"no exact B-rep: %s\"}\n", argv[2], json_text(found.why).c_str()); return 0; }
        const cgm::Stream s = cgm::frame(ByteView(st->data(), st->size()));
        std::vector<std::vector<std::uint32_t>> shown;
        std::string shown_error;
        try { shown = cgm::see_body_lists(ByteView(bytes.data(), bytes.size())); } catch (const DecodeError& e) { shown_error = e.what(); }
        std::vector<std::uint8_t>().swap(bytes);  // the stream is a copy
        const cgm::Ir ir = cgm::decode(s, shown, opt);
        std::size_t want = 0;
        for (const auto& r : s.records) want += r.type == 512;
        std::string feat;
        for (std::uint8_t b : s.features) { char h[4]; std::snprintf(h, sizeof h, "%02x", b); feat += h; }
        std::printf("{\"file\":\"%s\",\"dialect\":\"%s\",\"version\":\"%s\",\"level\":%u,\"features\":\"%s\",\"records\":%zu,\"faces\":%zu,\"faces_decoded\":%zu,\"shells\":%zu,\"surfaces\":%zu,\"pcurves\":%zu,\"edges\":%zu,\"see_body\":\"%s\",\"skipped\":[",
                    argv[2], cgm::dialect_name(s.dialect), s.version.c_str(), s.level, feat.c_str(), s.records.size(), want, ir.faces.size(), ir.shells.size(), ir.surfaces.size(), ir.pcurves.size(), ir.edges.size(), shown_error.empty() ? (shown.empty() ? "none" : "ok") : "malformed");
        for (std::size_t i = 0; i < ir.skipped.size(); ++i)
            std::printf("%s{\"id\":%u,\"type\":%u,\"why\":\"%s\"}", i ? "," : "", ir.skipped[i].id, ir.skipped[i].type, json_text(ir.skipped[i].why).c_str());
        std::printf("],\"warnings\":[");
        for (std::size_t i = 0; i < ir.warnings.size(); ++i)
            std::printf("%s{\"count\":%u,\"first_id\":%u,\"why\":\"%s\"}", i ? "," : "", ir.warnings[i].count, ir.warnings[i].first_id, json_text(ir.warnings[i].why).c_str());
        std::printf("]}\n");
        if (out) {
            const auto b = cgm::serialize(ir);
            FILE* f = std::fopen(out, "wb");
            if (!f || std::fwrite(b.data(), 1, b.size(), f) != b.size()) { std::fprintf(stderr, "cannot write %s\n", out); if (f) std::fclose(f); return 1; }
            std::fclose(f);
        }
    } catch (const std::exception& e) {
        std::printf("{\"file\":\"%s\",\"error\":\"%s\"}\n", argv[2], json_text(e.what()).c_str());
        return 1;
    }
    return 0;
}

// cgmrt CATPART...: CATPart encoder round trip of the exact B-rep, one JSON line per file: the part's CGM IR is written as
// a V5R19 CGM stream (encode/catpart) and read back; "same" when both IRs agree (encode/catpart/ir_compare.hpp).
static int cmd_cgmrt(int argc, char** argv) {
    namespace cgm = formats::catia::cgm;
    namespace cp = enc::catpart;
    int bad = 0;
    for (int i = 2; i < argc; ++i) {
        std::string result, why;
        std::size_t faces = 0;
        try {
            const auto bytes = read_file(argv[i]);
            const auto found = cgm::locate_stream(ByteView(bytes.data(), bytes.size()));
            if (!found.data) { result = "no-cgm"; why = found.why; }
            else {
                const cgm::Ir ir = cgm::decode(cgm::frame(ByteView(found.data->data(), found.data->size())));
                faces = ir.faces.size();
                try {
                    const auto st = cp::write_stream(cp::cgm_records(ir).records);
                    const cgm::Ir back = cgm::decode(cgm::frame(ByteView(st.data(), st.size())));
                    why = cp::compare(ir, back);
                    result = why.empty() ? "same" : "differs";
                } catch (const EncodeError& e) { result = "unsupported"; why = e.message(); }
            }
        } catch (const std::exception& e) { result = "error"; why = e.what(); }
        bad += result == "differs" || result == "error";
        std::printf("{\"file\":\"%s\",\"result\":\"%s\",\"faces\":%zu,\"why\":\"%s\"}\n", json_text(argv[i]).c_str(), result.c_str(), faces, json_text(why).c_str());
    }
    return bad ? 1 : 0;
}

// The container streams of a V5 store read back with read_v5: (class from the Data stream, the stream's entry).
static std::vector<std::pair<std::string, enc::v5_store::Entry*>> container_entries(const std::vector<std::uint8_t>& bytes, V5Read& r) {
    const auto data = formats::catia::read_data_stream(ByteView(bytes.data(), bytes.size()));
    if (!data) throw std::runtime_error("no Data stream");
    std::vector<std::pair<std::string, enc::v5_store::Entry*>> out;
    for (const auto& sec : data->sections)
        for (const auto& it : sec.items) {
            if (it.tag != 3 || it.body.size < 16) continue;
            char b[64];
            std::uint32_t g[4];
            for (int k = 0; k < 4; ++k) g[k] = load_be<std::uint32_t>(it.body.data + 4 * k);
            std::snprintf(b, sizeof b, "Cont_%x_%x_%x_%x", g[0], g[1], g[2], g[3]);
            for (auto& x : r.e)
                if (x.name == b) out.emplace_back(sec.cls, &x);
        }
    return out;
}

static bool is_osmx(const enc::v5_store::Entry& x) { return x.own.size() >= 4 && std::memcmp(x.own.data(), "OSMX", 4) == 0; }

// osmxrt V5_FILE...: every OSMX container (CATPrtCont, CATProdCont, ...) and the CATMFBRP container decoded to a
// document and built back; one JSON line per container: {"file", "container", "result": same | differs | open, "why"}.
static int cmd_osmxrt(int argc, char** argv) {
    namespace ox = enc::catpart::osmx;
    int bad = 0;
    for (int i = 2; i < argc; ++i) {
        auto line = [&](const std::string& cont, const char* result, const std::string& why) {
            std::printf("{\"file\":\"%s\",\"container\":\"%s\",\"result\":\"%s\",\"why\":\"%s\"}\n", json_text(argv[i]).c_str(), json_text(cont).c_str(), result, json_text(why).c_str());
        };
        try {
            const auto bytes = read_file(argv[i]);
            auto r = read_v5(bytes);
            for (const auto& [cls, x] : container_entries(bytes, r)) {
                const bool mf = cls == "CATMFBRP";
                if (!mf && !is_osmx(*x)) continue;
                try {
                    const ByteView v(x->own.data(), x->own.size());
                    const auto back = mf ? enc::catpart::mfbrp::build(enc::catpart::mfbrp::decode(v)) : ox::build(ox::decode(v));
                    const bool same = back == x->own;
                    bad += !same;
                    line(cls, same ? "same" : "differs", "");
                } catch (const DecodeError& e) { line(cls, "open", e.message()); }
            }
        } catch (const std::exception& e) { ++bad; line("", "error", e.what()); }
    }
    return bad ? 1 : 0;
}

// catpartgen IN.CATPart OUT.CATPart [--part NAME] [--product NAME] [--solid NAME] [--colour RRGGBBAA] [--stamps D]:
// an experiment for CATIA. The part's CATPrtCont and CATProdCont are decoded to documents, edited and built again
// by the OSMX codec (not copied): the part (MechanicalPart), product (ASMPRODUCT) and solid (Solid) renamed wherever
// their names occur, the solid's colour (VPMesh extension record), every object stamp moved by D. Every other stream
// is kept; the store is written with the file's own layout.
static int cmd_catpartgen(int argc, char** argv) {
    if (argc < 4) return 2;
    namespace ox = enc::catpart::osmx;
    try {
        std::string part, product, solid;
        std::optional<std::uint32_t> colour;
        std::int64_t dstamp = 0;
        for (int i = 4; i + 1 < argc; i += 2) {
            const std::string k = argv[i], v = argv[i + 1];
            if (k == "--part") part = v;
            else if (k == "--product") product = v;
            else if (k == "--solid") solid = v;
            else if (k == "--colour") colour = std::uint32_t(std::stoul(v, nullptr, 16));
            else if (k == "--stamps") dstamp = std::stoll(v);
            else throw std::runtime_error("unknown option " + k);
        }
        const auto bytes = read_file(argv[2]);
        auto r = read_v5(bytes);
        std::vector<std::pair<ox::Document, enc::v5_store::Entry*>> docs;
        std::map<std::string, std::string> to;
        for (const auto& [cls, x] : container_entries(bytes, r)) {
            if ((cls != "CATPrtCont" && cls != "CATProdCont") || !is_osmx(*x)) continue;
            docs.emplace_back(ox::decode(ByteView(x->own.data(), x->own.size())), x);
            for (const auto& o : docs.back().first.objects) {
                const auto& h = o.header;
                if (h.cls == "MechanicalPart" && !part.empty()) to[h.name] = part;
                if (h.cls == "ASMPRODUCT" && !product.empty()) to[h.name] = product;
                if (h.cls == "Solid" && !solid.empty()) to[h.name] = solid;
            }
        }
        if (docs.size() != 2) throw std::runtime_error("CATPrtCont and CATProdCont expected");
        int coloured = 0;
        for (auto& [d, x] : docs) {
            ox::rename(d, to);
            for (auto& o : d.objects) {
                if (dstamp) {
                    if (!o.header.guid) o.header.stamp = std::uint64_t(std::int64_t(o.header.stamp) + dstamp);
                    if (o.trailer.has_stamp) o.trailer.stamp = std::uint64_t(std::int64_t(o.trailer.stamp) + dstamp);
                }
                if (colour && o.header.cls == "Solid" && o.ext)
                    for (auto& e : *o.ext)
                        if (e.name == "VPMesh" && e.value.k == ox::Value::K::Packed && e.value.n == 0xec && e.value.b.size() == 6) {
                            for (int k = 0; k < 4; ++k) e.value.b[2 + k] = std::uint8_t(*colour >> (24 - 8 * k));
                            ++coloured;
                        }
            }
            x->own = ox::build(d);
        }
        if (colour && !coloured) throw std::runtime_error("no solid colour record (VPMesh) to set");
        r.lay.defer_top_lists = true;
        const auto result = enc::v5_store::write(r.lay, r.e, "CATPart");
        std::ofstream(argv[3], std::ios::binary).write(reinterpret_cast<const char*>(result.data()), std::streamsize(result.size()));
        std::printf("%s: %zu names renamed, %d colour records, file %zu -> %zu bytes\n", argv[3], to.size(), coloured, bytes.size(), result.size());
    } catch (const std::exception& ex) {
        std::fprintf(stderr, "catpartgen: %s\n", ex.what());
        return 1;
    }
    return 0;
}

// cgmrec CATPART [--raw]: every CGM record in canonical (varint-dialect) form, one JSON line each:
// {"id", "type", "refs", "p" [, "body" with --raw]} or {"id", "type", "code", "error", "body"}.
static int cmd_cgmrec(int argc, char** argv) {
    if (argc < 3) return 2;
    auto bytes = read_file(argv[2]);
    const bool with_body = argc > 3 && std::string(argv[3]) == "--raw";
    namespace cgm = formats::catia::cgm;
    try {
        const auto st = cgm::find_stream(ByteView(bytes.data(), bytes.size()));
        if (!st) return 1;
        const cgm::Stream s = cgm::frame(ByteView(st->data(), st->size()));
        const auto layout = cgm::compact_layout(s);
        std::vector<cgm::CanonicalRecord> canon;
        if (layout) canon = cgm::canonical_records(s, *layout);
        for (std::size_t i = 0; i < s.records.size(); ++i) {
            const cgm::Record& r = s.records[i];
            std::vector<std::uint32_t> refs;
            ByteView p;
            if (layout && !canon[i].error.empty()) {
                std::printf("{\"id\":%u,\"type\":%u,\"code\":%u,\"error\":\"%s\",\"body\":\"", r.id, r.type, r.code, json_text(canon[i].error).c_str());
                print_hex(r.body);
                std::printf("\"}\n");
                continue;
            }
            if (layout) {
                refs = canon[i].c.refs;
                p = ByteView(canon[i].c.payload.data(), canon[i].c.payload.size());
            } else {
                std::size_t k = 0;
                const std::uint32_t n = cgm::varint(r.body, k);
                for (std::uint32_t j = 0; j < n; ++j) refs.push_back(cgm::varint(r.body, k));
                p = ByteView(r.body.data + k, r.body.size - k);
            }
            std::printf("{\"id\":%u,\"type\":%u,\"refs\":[", r.id, r.type);
            for (std::size_t j = 0; j < refs.size(); ++j) std::printf("%s%u", j ? "," : "", refs[j]);
            std::printf("],\"p\":\"");
            print_hex(p);
            if (with_body) {
                std::printf("\",\"body\":\"");
                print_hex(r.body);
            }
            std::printf("\"}\n");
        }
    } catch (const std::exception& e) {
        std::fprintf(stderr, "%s\n", e.what());
        return 1;
    }
    return 0;
}

static int cmd_objects(int argc, char** argv) {
    if (argc < 3) return 2;
    auto bytes = read_file(argv[2]);
    const std::string filter = argc > 3 ? argv[3] : "";
    try {
        auto streams = formats::catia::parse_streams(ByteView(bytes.data(), bytes.size()));
        auto spec = formats::catia::parse_spec_streams(ByteView(bytes.data(), bytes.size()));
        for (const auto& f : spec.failed) std::printf("container @%zu (%zu bytes) not decoded: %s (at byte %zu)\n", f.offset, f.size, f.message.c_str(), f.error_offset);
        for (auto& sp : spec.streams) streams.push_back(std::move(sp));
        for (auto& st : streams) {
            formats::catia::parse_records(st);
            std::printf("stream @%zu: %zu objects%s\n", st.offset, st.objects.size(), st.spec_version ? (" (SPEC v" + std::to_string(st.spec_version) + ")").c_str() : "");
            for (const auto& o : st.objects) {
                const std::string cls = st.name(o.cls);
                if (!filter.empty() && cls.find(filter) == std::string::npos) continue;
                std::printf("  #%u %s '%s' flag %u @%zu\n", o.id, cls.c_str(), st.name(o.name).c_str(), o.flag, o.offset);
                for (const auto& c : o.chunks) {
                    std::string v = formats::catia::value_text(st, c.value);
                    if (v.empty()) v = "-";
                    if (v.size() > 200) v = v.substr(0, 200) + "... (" + std::to_string(v.size()) + " chars)";
                    std::printf("      %s = %s\n", st.name(c.attr).c_str(), v.c_str());
                }
                std::string h;
                for (const auto& t : formats::catia::relation_header(o)) {
                    if (t.is_blob || t.is_guid) {
                        h += t.is_guid ? " guid[" : " blob[";
                        for (std::size_t k = 0; k < t.blob.size && k < 20; ++k) { char b[4]; std::snprintf(b, sizeof b, "%02x", t.blob[k]); h += b; }
                        h += "]";
                    } else {
                        h += " " + std::to_string(t.number);
                    }
                }
                if (!h.empty()) std::printf("      header:%s\n", h.c_str());
                for (const auto& r : formats::catia::relations(st, o)) {
                    std::string ids;
                    for (auto id : r.objects) ids += " " + std::to_string(id);
                    std::printf("      -> %s:%s\n", st.name(r.attr).c_str(), ids.c_str());
                }
            }
        }
    } catch (const DecodeError& e) {
        std::printf("error: %s\n", e.what());
        return 1;
    }
    return 0;
}


static int cmd_convert(int argc, char** argv) {
    if (argc < 4) return 2;
    const fs::path in = argv[2], out = argv[3];
    std::string format;
    EncodeOptions opt;
    bool strict = false;
    for (int i = 4; i < argc; ++i) {
        const std::string a = argv[i];
        if (a == "--format" && i + 1 < argc) format = argv[++i];
        else if (a == "--variant" && i + 1 < argc) opt.variant = argv[++i];
        else if (a == "--threads" && i + 1 < argc) opt.threads = unsigned(std::atoi(argv[++i]));
        else if (a == "--strict") strict = true;
        else { std::fprintf(stderr, "convert: unknown argument %s\n", a.c_str()); return 2; }
    }
    try {
        auto bytes = read_file(in);
        DecodeOptions dopt = options_for(in);
        const Scene scene = decode(ByteView(bytes.data(), bytes.size()), in.filename().string(), dopt);
        opt.base_name = out.stem().string();
        const EncodeResult r = encode(scene, format.empty() ? out.filename().string() : format, opt);
        const fs::path dir = out.parent_path();
        for (std::size_t k = 0; k < r.files.size(); ++k) {
            const fs::path target = k == 0 ? out : dir / r.files[k].path;
            std::ofstream(target, std::ios::binary).write(reinterpret_cast<const char*>(r.files[k].bytes.data()), std::streamsize(r.files[k].bytes.size()));
            std::printf("wrote %s (%zu bytes)\n", target.string().c_str(), r.files[k].bytes.size());
        }
        for (const Loss& l : r.losses) std::printf("loss: %s: %s\n", l.feature.c_str(), l.detail.c_str());
        return strict && !r.losses.empty() ? 1 : 0;
    } catch (const std::exception& e) {
        std::fprintf(stderr, "convert: %s\n", e.what());
        return 1;
    }
}

static int cmd_roundtrip(int argc, char** argv) {
    double max_mb = 1e9;
    unsigned threads = 0;
    std::vector<fs::path> files;
    for (int i = 2; i < argc; ++i) {
        const std::string a = argv[i];
        if (a == "--max-mb" && i + 1 < argc) { max_mb = std::atof(argv[++i]); continue; }
        if (a == "--threads" && i + 1 < argc) { threads = unsigned(std::atoi(argv[++i])); continue; }
        std::error_code ec;
        if (fs::is_directory(argv[i], ec)) {
            for (fs::recursive_directory_iterator it(argv[i], fs::directory_options::skip_permission_denied, ec), end; it != end; it.increment(ec))
                if (!ec && it->is_regular_file(ec)) files.push_back(it->path());
        } else {
            files.push_back(argv[i]);
        }
    }
    std::sort(files.begin(), files.end());
    struct Tally { int files = 0, exact = 0, diff = 0, error = 0, lossy = 0; };
    std::map<std::string, Tally> tally;
    int skipped = 0;
    for (const fs::path& p : files) {
        std::string ext = p.extension().string();
        if (!ext.empty()) ext.erase(0, 1);
        std::transform(ext.begin(), ext.end(), ext.begin(), ::tolower);
        const Encoder* e = find_encoder_for_extension(ext);
        if (!e) continue;
        std::error_code ec;
        if (double(fs::file_size(p, ec)) > max_mb * 1e6) { ++skipped; continue; }
        Scene scene;
        auto bytes = read_file(p);
        try {
            scene = decode(ByteView(bytes.data(), bytes.size()), p.filename().string(), options_for(p));
        } catch (const std::exception&) {
            continue;  // not decodable: the corpus command reports those
        }
        std::vector<std::string_view> variants = e->info().variants;
        if (variants.empty()) variants.push_back("");
        for (std::string_view v : variants) {
            Tally& t = tally[std::string(e->info().id) + (v.empty() ? "" : "/" + std::string(v))];
            ++t.files;
            EncodeOptions opt;
            opt.variant = std::string(v);
            opt.threads = threads;
            try {
                const RoundTrip r = round_trip(scene, e->info().id, opt);
                t.lossy += !r.encoded.losses.empty();
                if (r.diff.empty()) { ++t.exact; continue; }
                ++t.diff;
                std::printf("DIFF %s [%s]: %s\n", p.string().c_str(), std::string(v).c_str(), r.diff.front().c_str());
                for (const Loss& l : r.encoded.losses) std::printf("     loss %s: %s\n", l.feature.c_str(), l.detail.c_str());
            } catch (const std::exception& ex) {
                ++t.error;
                std::printf("ERROR %s [%s]: %s\n", p.string().c_str(), std::string(v).c_str(), ex.what());
            }
        }
    }
    for (const auto& [name, t] : tally)
        std::printf("%-14s files %4d  exact %4d  differ %3d  error %3d  with losses %3d\n", name.c_str(), t.files, t.exact, t.diff, t.error, t.lossy);
    if (skipped) std::printf("skipped %d files above %g MB\n", skipped, max_mb);
    return 0;
}

int main(int argc, char** argv) {
    const std::string cmd = argc > 1 ? argv[1] : "";
    if (cmd == "info") return cmd_info(argc, argv);
    if (cmd == "convert") return cmd_convert(argc, argv);
    if (cmd == "roundtrip") return cmd_roundtrip(argc, argv);
    if (cmd == "gen") return cmd_gen(argc, argv);
    if (cmd == "corpus") return cmd_corpus(argc, argv);
    if (cmd == "compare") return cmd_compare(argc, argv);
    if (cmd == "triangles") return cmd_triangles(argc, argv);
    if (cmd == "ply") return cmd_ply(argc, argv);
    if (cmd == "viewmesh") return cmd_viewmesh(argc, argv);
    if (cmd == "svg") return cmd_svg(argc, argv);
    if (cmd == "dxfcheck") return cmd_dxfcheck(argc, argv);
    if (cmd == "benchsuite") return benchsuite(argc, argv);
    if (cmd == "hash") return cmd_hash(argc, argv);
    if (cmd == "scenehash") return cmd_scenehash(argc, argv);
    if (cmd == "tree") return cmd_tree(argc, argv);
    if (cmd == "objects") return cmd_objects(argc, argv);
    if (cmd == "streams") return cmd_streams(argc, argv);
    if (cmd == "cgm") return cmd_cgm(argc, argv);
    if (cmd == "cgmrec") return cmd_cgmrec(argc, argv);
    if (cmd == "cgmrt") return cmd_cgmrt(argc, argv);
    if (cmd == "restore") return cmd_restore(argc, argv);
    if (cmd == "cgmswap") return cmd_cgmswap(argc, argv);
    if (cmd == "osmxrt") return cmd_osmxrt(argc, argv);
    if (cmd == "catpartgen") return cmd_catpartgen(argc, argv);
    std::fprintf(stderr, "usage: cadcli info FILE... | convert IN OUT [--format ID] [--variant V] [--strict] | roundtrip PATH... [--max-mb N] | gen OUT_DIR | corpus DIR... | compare A B TOL | triangles FILE | ply FILE OUT | svg FILE OUT [PX] | benchsuite PATH... [--encode] [--threads A,B] [--raw F] [--write F] [--check F] [--speedup K] | tree FILE | objects CATIA_FILE [CLASS] | streams CATIA_FILE | cgm CATPART [OUT.cgmir] | cgmrec CATPART [--raw] | cgmrt CATPART... | restore V5_FILE... | cgmswap IN.CATPart OUT.CATPart | osmxrt V5_FILE... | catpartgen IN.CATPart OUT.CATPart [--part N] [--product N] [--solid N] [--colour RRGGBBAA] [--stamps D]\n");
    return 2;
}
