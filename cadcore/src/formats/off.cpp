// OFF (Object File Format, Geomview) — ASCII and "OFF BINARY".
//
// Header keyword [ST][C][N][4]OFF (the prefixes announce per-vertex texture,
// colour, normal and homogeneous coordinates), then "nv nf ne" (may share the
// keyword's line). Vertices: x y z [w] [nx ny nz] [colour] [s t].
// Faces: n i0 .. in-1 [colour], colour = r g b [a] as 0..1 floats or 0..255 ints.
// Binary: big-endian i32 counts, f32 vertex data, faces as i32 n, n * i32, i32 k, k * f32 (colours are floats 0..1).
// Normals and vertex colours are kept per vertex; a face colour is a group (one colour for all faces: Mesh::color).
// A file without faces is a point cloud.
#include <algorithm>
#include <bit>
#include <string>
#include <vector>

#include "core/parallel.hpp"
#include "core/text.hpp"
#include "formats/registry.hpp"

namespace cadcore::formats {
namespace {

struct Header {
    bool st = false, c = false, n = false, four = false, binary = false;
    std::size_t keyword_len = 0;
};

bool parse_keyword(std::string_view s, Header& h) {
    std::size_t i = 0;
    if (s.substr(i, 2) == "ST") { h.st = true; i += 2; }
    if (s.substr(i, 1) == "C") { h.c = true; ++i; }
    if (s.substr(i, 1) == "N") { h.n = true; ++i; }
    if (s.substr(i, 1) == "4") { h.four = true; ++i; }
    if (s.substr(i, 3) != "OFF") return false;
    i += 3;
    if (i != s.size()) return false;
    h.keyword_len = i;
    return true;
}

int sniff(ByteView d, std::string_view ext) {
    text::Cursor c(d.text().substr(0, std::min<std::size_t>(d.size, 256)));
    c.skip_ws_and_newlines();
    Header h;
    if (parse_keyword(c.token(), h)) return 2;
    return ext == "off" ? 1 : 0;
}

// `floats`: the values are known to be 0..1 floats (binary files); otherwise they are, when all at most 1, read as
// 0..1 floats and else as 0..255 integers.
Color color_from(const double* v, int n, bool floats = false) {
    bool unit = true;
    for (int i = 0; i < n; ++i) unit &= v[i] <= 1.0 || floats;
    auto cv = [&](double x) { return std::uint8_t(unit ? (x <= 0 ? 0 : x >= 1 ? 255 : x * 255 + 0.5) : (x < 0 ? 0 : x > 255 ? 255 : x)); };
    return {cv(v[0]), cv(v[1]), cv(v[2]), n >= 4 ? cv(v[3]) : std::uint8_t(255)};
}

void add_face_color(Mesh& m, std::uint32_t tri_before, Color c) {
    std::uint32_t tri_after = std::uint32_t(m.triangle_count());
    if (!m.groups.empty() && m.groups.back().color == c && m.groups.back().first + m.groups.back().count == tri_before)
        m.groups.back().count += tri_after - tri_before;
    else
        m.groups.push_back({tri_before, tri_after - tri_before, c});
}

// One colour for every triangle is the mesh colour; a mesh without triangles is a point cloud.
void finish_mesh(Mesh& m) {
    if (m.groups.size() == 1 && m.groups[0].count == m.triangle_count()) {
        m.color = m.groups[0].color;
        m.groups.clear();
    }
    if (m.indices.empty()) m.topology = Topology::Points;
}

float f32be_at(const std::uint8_t* p) { return std::bit_cast<float>(load_be<std::uint32_t>(p)); }

// Binary vertices [0, nv) at p, `rec` bytes each, all inside the data: written to m (sized by the caller) on up to
// `threads` threads, as the sequential loop of decode_binary writes them.
void binary_vertices(const std::uint8_t* p, std::size_t rec, std::uint32_t nv, const Header& h, Mesh& m, unsigned threads) {
    const int dim = h.four ? 4 : 3;
    parallel_for(nv, 1 << 14, threads, [&](std::size_t b0, std::size_t e0) {
        for (std::size_t i = b0; i < e0; ++i) {
            const std::uint8_t* q = p + i * rec;
            float v[4] = {0, 0, 0, 1};
            for (int k = 0; k < dim; ++k) v[k] = f32be_at(q + 4 * k);
            q += 4 * dim;
            if (h.four && v[3] != 0) { v[0] /= v[3]; v[1] /= v[3]; v[2] /= v[3]; }
            float* out = &m.positions[i * 3];
            out[0] = v[0], out[1] = v[1], out[2] = v[2];
            if (h.n) {
                for (int k = 0; k < 3; ++k) m.normals[i * 3 + std::size_t(k)] = f32be_at(q + 4 * k);
                q += 12;
            }
            if (h.c) {
                double col[4];
                for (int k = 0; k < 4; ++k) col[k] = f32be_at(q + 4 * k);
                const Color c = color_from(col, 4, true);
                std::uint8_t* o = &m.colors[i * 4];
                o[0] = c.r, o[1] = c.g, o[2] = c.b, o[3] = c.a;
            }
        }
    });
}

// Binary faces [0, nf) at p when every face has the corner and colour counts of the first (a triangle mesh): their
// triangles and colour groups, as the sequential loop of decode_binary makes them, on up to `threads` threads.
// False when a face differs, an index is out of range or the faces do not fit in [p, end): the sequential loop decides.
bool binary_faces(const std::uint8_t* p, const std::uint8_t* end, std::uint32_t nf, std::uint32_t nv, Mesh& m, unsigned threads) {
    if (nf == 0 || end - p < 8) return false;
    const std::uint32_t n = load_be<std::uint32_t>(p);
    if (n > nv || n > 64 || std::size_t(end - p) < 8 + 4 * std::size_t(n)) return false;
    const std::uint32_t nc = load_be<std::uint32_t>(p + 4 + 4 * std::size_t(n));
    if (nc > 4) return false;
    const std::size_t rec = 8 + 4 * std::size_t(n) + 4 * std::size_t(nc);
    if (std::size_t(end - p) / rec < nf) return false;
    const std::size_t tris = n >= 3 ? n - 2 : 0;
    m.indices.resize(std::size_t(nf) * tris * 3);
    struct Part { std::vector<FaceGroup> runs; bool ok = true; };  // colour runs: first face, faces, colour
    const std::size_t parts = std::max<std::size_t>(1, std::min<std::size_t>(thread_count(threads), nf >> 14));
    std::vector<Slot<Part>> out(parts);
    parallel_for(parts, 1, threads, [&](std::size_t k0, std::size_t k1) {
        for (std::size_t k = k0; k < k1; ++k) {
            Part& part = out[k].value;
            const std::size_t f0 = std::size_t(nf) * k / parts, f1 = std::size_t(nf) * (k + 1) / parts;
            std::uint32_t idx[64];
            std::uint32_t* t = m.indices.data() + f0 * tris * 3;
            for (std::size_t f = f0; f < f1; ++f) {
                const std::uint8_t* q = p + f * rec;
                if (load_be<std::uint32_t>(q) != n || load_be<std::uint32_t>(q + 4 + 4 * std::size_t(n)) != nc) { part.ok = false; return; }
                for (std::uint32_t j = 0; j < n; ++j) {
                    idx[j] = load_be<std::uint32_t>(q + 4 + 4 * std::size_t(j));
                    if (idx[j] >= nv) { part.ok = false; return; }
                }
                for (std::uint32_t j = 1; j + 1 < n; ++j, t += 3) t[0] = idx[0], t[1] = idx[j], t[2] = idx[j + 1];
                if (nc >= 3) {
                    double col[4];
                    for (std::uint32_t j = 0; j < nc; ++j) col[j] = f32be_at(q + 8 + 4 * std::size_t(n) + 4 * std::size_t(j));
                    const Color c = color_from(col, int(nc), true);
                    if (!part.runs.empty() && part.runs.back().color == c) ++part.runs.back().count;
                    else part.runs.push_back({std::uint32_t(f), 1, c});
                }
            }
        }
    });
    for (const auto& slot : out)
        if (!slot.value.ok) {
            m.indices.clear();
            return false;
        }
    // one add_face_color per face: a run of faces of one colour extends one group
    for (const auto& slot : out)
        for (const FaceGroup& run : slot.value.runs) {
            const auto before = std::uint32_t(run.first * tris), after = std::uint32_t((run.first + run.count) * tris);
            if (!m.groups.empty() && m.groups.back().color == run.color && m.groups.back().first + m.groups.back().count == before)
                m.groups.back().count += after - before;
            else
                m.groups.push_back({before, after - before, run.color});
        }
    return true;
}

Scene decode_binary(ByteView d, std::size_t pos, const Header& h, unsigned threads) {
    Reader r(d, pos);
    const std::uint32_t nv = r.u32be(), nf = r.u32be();
    r.u32be();  // edges
    if (std::uint64_t(nv) * 12 > d.size) fail(ErrorCode::Malformed, "vertex count exceeds file size");
    Mesh m;
    const int dim = h.four ? 4 : 3;
    const std::size_t vrec = 4 * std::size_t(dim) + (h.n ? 12 : 0) + (h.c ? 16 : 0) + (h.st ? 8 : 0);
    if (std::size_t(nv) <= r.remaining() / vrec) {  // all vertices inside the data
        m.positions.resize(std::size_t(nv) * 3);
        if (h.n) m.normals.resize(std::size_t(nv) * 3);
        if (h.c) m.colors.resize(std::size_t(nv) * 4);
        binary_vertices(d.data + r.pos(), vrec, nv, h, m, threads);
        r.skip(vrec * nv);
    }
    const bool fast_faces = m.vertex_count() == nv && binary_faces(d.data + r.pos(), d.data + d.size, nf, nv, m, threads);
    for (std::uint32_t i = m.vertex_count() == nv ? nv : 0; i < nv; ++i) {
        float v[4] = {0, 0, 0, 1};
        for (int k = 0; k < dim; ++k) v[k] = r.f32be();
        if (h.four && v[3] != 0) { v[0] /= v[3]; v[1] /= v[3]; v[2] /= v[3]; }
        m.positions.insert(m.positions.end(), {v[0], v[1], v[2]});
        if (h.n)
            for (int k = 0; k < 3; ++k) m.normals.push_back(r.f32be());
        if (h.c) {
            double col[4];
            for (double& c : col) c = r.f32be();
            const Color c = color_from(col, 4, true);
            m.colors.insert(m.colors.end(), {c.r, c.g, c.b, c.a});
        }
        if (h.st) r.skip(8);
    }
    for (std::uint32_t f = 0; !fast_faces && f < nf; ++f) {
        std::uint32_t n = r.u32be();
        if (n > nv) fail(ErrorCode::Malformed, "face larger than vertex count", r.pos());
        std::vector<std::uint32_t> idx(n);
        for (auto& i : idx) {
            i = r.u32be();
            if (i >= nv) fail(ErrorCode::Malformed, "face index out of range", r.pos());
        }
        std::uint32_t before = std::uint32_t(m.triangle_count());
        for (std::uint32_t k = 1; k + 1 < n; ++k) m.indices.insert(m.indices.end(), {idx[0], idx[k], idx[k + 1]});
        std::uint32_t nc = r.u32be();
        if (nc > 4) fail(ErrorCode::Malformed, "face colour with more than 4 components", r.pos());
        double col[4];
        for (std::uint32_t k = 0; k < nc; ++k) col[k] = r.f32be();
        if (nc >= 3) add_face_color(m, before, color_from(col, int(nc), true));
    }
    finish_mesh(m);
    Scene s;
    s.format = "off-binary";
    s.meshes.push_back(std::move(m));
    return s;
}

Scene decode(ByteView d, const DecodeOptions& options) {
    std::string utf8;
    text::Cursor c(text::as_utf8(d.text(), utf8));
    c.set_hash_comments(true);
    c.skip_ws_and_newlines();
    Header h;
    if (!parse_keyword(c.token(), h)) fail(ErrorCode::Malformed, "missing OFF keyword", c.offset());
    std::string_view after = c.token();
    if (after == "BINARY") {
        c.next_line();
        return decode_binary(d, c.position(), h, options.threads);
    }
    if (!after.empty()) c.set_position(c.position() - after.size());
    auto skip_comments = [](text::Cursor& k) {
        k.skip_ws_and_newlines();
        while (k.peek() == '#') { k.next_line(); k.skip_ws_and_newlines(); }
    };
    skip_comments(c);
    const long long nv = c.integer_any("vertex count");
    const long long nf = c.integer_any("face count");
    long long ne = 0;
    c.try_int(ne);
    if (nv < 0 || nf < 0 || std::uint64_t(nv) > d.size) fail(ErrorCode::Malformed, "bad OFF counts");
    Mesh m;
    const std::string_view text = c.text();
    text::LineIndex lines;  // built on first use
    const unsigned threads = options.threads;
    auto cursor_at = [&](std::size_t at) {
        text::Cursor k(text);
        k.set_hash_comments(true);
        k.set_position(at);
        return k;
    };
    // The records are read on raw pointers (text::Scan: the rules of the Cursor with '#' comments); k is moved past them.
    auto scan_at = [&](const text::Cursor& k) { return text::Scan{text.data() + k.position(), text.data() + text.size(), text.data()}; };
    // vertex records -> positions (+ colours)
    struct Verts { std::vector<float> pos, nrm; std::vector<std::uint8_t> col; };
    auto vertices = [&](text::Cursor& k, std::size_t n, Verts& o) {
        text::Scan s = scan_at(k);
        o.pos.resize(n * 3);
        if (h.n) o.nrm.resize(n * 3);
        if (h.c) o.col.resize(n * 4);
        const int dim = h.four ? 4 : 3;
        for (std::size_t i = 0; i < n; ++i) {
            s.blank();
            double v[4] = {0, 0, 0, 1};
            for (int j = 0; j < dim; ++j) v[j] = s.need<double>("vertex coordinate");
            if (h.four && v[3] != 0) { v[0] /= v[3]; v[1] /= v[3]; v[2] /= v[3]; }
            float* p = &o.pos[i * 3];
            p[0] = float(v[0]), p[1] = float(v[1]), p[2] = float(v[2]);
            double rest[16];
            int nr = 0;
            while (nr < 16 && s.number(rest[nr])) ++nr;
            if (h.n)
                for (int j = 0; j < 3; ++j) o.nrm[i * 3 + std::size_t(j)] = j < nr ? float(rest[j]) : 0.0f;
            if (h.c) {
                const int off = h.n ? 3 : 0;
                const int ncol = nr - off - (h.st ? 2 : 0);
                const Color col = ncol >= 3 ? color_from(rest + off, ncol >= 4 ? 4 : 3) : Color{200, 200, 200, 255};
                std::uint8_t* q = &o.col[i * 4];
                q[0] = col.r, q[1] = col.g, q[2] = col.b, q[3] = col.a;
            }
            s.next_line();
        }
        k.set_position(s.offset());
    };
    // face records -> triangles, and per run of faces of one colour (triangles, colour, has colour)
    struct FaceCol { std::uint32_t triangles; Color color; bool colored; };
    struct Faces { std::vector<std::uint32_t> idx; std::vector<FaceCol> faces; };
    auto face_records = [&](text::Cursor& k, std::size_t n, Faces& o) {
        text::Scan s = scan_at(k);
        std::vector<std::uint32_t> idx;
        o.idx.reserve(n * 3);
        for (std::size_t f = 0; f < n; ++f) {
            s.blank();
            const long long sz = s.need<long long>("face size");
            if (sz < 0 || sz > nv) fail(ErrorCode::Malformed, "bad face size", s.offset());
            idx.resize(std::size_t(sz));
            for (auto& i : idx) {
                const long long v = s.need<long long>("face index");
                if (v < 0 || v >= nv) fail(ErrorCode::Malformed, "face index out of range", s.offset());
                i = std::uint32_t(v);
            }
            const std::size_t before = o.idx.size();
            for (std::size_t j = 1; j + 1 < idx.size(); ++j) o.idx.insert(o.idx.end(), {idx[0], idx[j], idx[j + 1]});
            double col[4];
            int ncol = 0;
            while (ncol < 4 && s.number(col[ncol])) ++ncol;
            const FaceCol fc{std::uint32_t((o.idx.size() - before) / 3), ncol >= 3 ? color_from(col, ncol) : Color{200, 200, 200, 255}, ncol >= 3};
            if (!o.faces.empty() && o.faces.back().color == fc.color && o.faces.back().colored == fc.colored) o.faces.back().triangles += fc.triangles;
            else o.faces.push_back(fc);
            s.next_line();
        }
        k.set_position(s.offset());
    };
    // Records one per line are parsed in parallel pieces; anything else sequentially.
    auto run = [&](std::size_t count, auto& outs, auto&& parse_part) {
        std::size_t parts = 1;
        std::size_t end = std::string_view::npos;
        if (count >= 8192) {
            if (lines.empty()) lines = text::LineIndex(text, 0, threads);
            outs.assign(kMaxThreads, {});
            end = text::parallel_line_records(lines, c.position(), count, threads, parts,
                                              [&](std::size_t k, std::size_t at, std::size_t, std::size_t n) {
                                                  auto kc = cursor_at(at);
                                                  outs[k].value = {};
                                                  parse_part(kc, n, outs[k].value);
                                                  return kc.position();
                                              });
        }
        if (end == std::string_view::npos) {
            parts = 1;
            outs.assign(1, {});
            parse_part(c, count, outs[0].value);
        } else {
            c.set_position(end);
        }
        return parts;
    };
    if (c.at_eol()) c.next_line();  // records start on the next line (the sequential parse skips this newline too)
    std::vector<Slot<Verts>> vo;
    const std::size_t vparts = run(std::size_t(nv), vo, vertices);
    append_all(m.positions, vparts, [&](std::size_t k) -> auto& { return vo[k].value.pos; }, threads);
    append_all(m.normals, vparts, [&](std::size_t k) -> auto& { return vo[k].value.nrm; }, threads);
    append_all(m.colors, vparts, [&](std::size_t k) -> auto& { return vo[k].value.col; }, threads);
    std::vector<Slot<Faces>> fo;
    const std::size_t fparts = run(std::size_t(nf), fo, face_records);
    append_all(m.indices, fparts, [&](std::size_t k) -> auto& { return fo[k].value.idx; }, threads);
    std::vector<std::pair<std::uint32_t, Color>> face_cols;  // (first triangle, colour) per face
    bool any_color = false;
    std::uint32_t tri = 0;
    for (std::size_t k = 0; k < fparts; ++k)
        for (const FaceCol& f : fo[k].value.faces) {
            face_cols.push_back({tri, f.color});
            any_color |= f.colored;
            tri += f.triangles;
        }
    if (any_color) {
        for (std::size_t f = 0; f < face_cols.size(); ++f) {
            std::uint32_t end = f + 1 < face_cols.size() ? face_cols[f + 1].first : std::uint32_t(m.triangle_count());
            Color col = face_cols[f].second;
            if (!m.groups.empty() && m.groups.back().color == col)
                m.groups.back().count += end - face_cols[f].first;
            else
                m.groups.push_back({face_cols[f].first, end - face_cols[f].first, col});
        }
    }
    finish_mesh(m);
    Scene s;
    s.format = "off-ascii";
    s.meshes.push_back(std::move(m));
    return s;
}

}  // namespace

const Decoder& off() {
    static const SimpleDecoder d({"off", "Object File Format (Geomview)", {"off"}}, sniff, decode);
    return d;
}

}  // namespace cadcore::formats
