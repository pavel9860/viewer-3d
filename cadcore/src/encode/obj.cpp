// Wavefront OBJ + MTL encoder. The format rules are the ones src/formats/obj.cpp reads.
//
// One "o name" object per mesh, with its own "v" lines (so object-local vertex numbering is explicit),
// optionally "vn" lines (one per vertex, or one per triangle for triangle normals; faces then use v//vn), and
// triangular "f" faces.
// Vertex colours use the common extension "v x y z r g b" with r, g, b as 0..1 floats.
// Face colours: every face group (and every gap between groups, in the mesh colour) is one "usemtl"
// segment; a material is "newmtl cRRGGBBAA" with "Kd r g b" (0..1) and "d alpha" in <base_name>.mtl,
// referenced by "mtllib <base_name>.mtl". Without any non-default colour or group neither is written.
// Polylines: their points as "v" lines after the meshes, then one "l" statement per polyline.
// Point clouds: "v" lines and "p" statements.
// Floats are the shortest decimal text that reads back as the same float; colour channels are
// c / 255 as float, which reads back as c.
// Polyline colours: "usemtl" before an "l" statement sets its colour (Wavefront OBJ: the material applies to "the element
// following it"); a polyline that follows no usemtl is black.
// Not storable, returned as losses: tree and transforms (applied), vertex-colour alpha, the normals of point clouds
// (a "p" statement has no normal index).
#include <map>
#include <optional>

#include "encode/common.hpp"
#include "encode/encoders.hpp"

namespace cadcore::enc {
namespace {

std::string material_name(Color c) {
    static const char* hex = "0123456789abcdef";
    std::string s = "c";
    for (std::uint8_t v : {c.r, c.g, c.b, c.a}) { s += hex[v >> 4]; s += hex[v & 15]; }
    return s;
}

std::string line_safe(const std::string& name, Losses& losses) {
    std::string out = name;
    for (char& ch : out)
        if (ch == '\n' || ch == '\r' || ch == '\0') { ch = ' '; losses.add("mesh-names", "line breaks or NUL bytes in a name replaced by spaces"); }
    return out;
}

// "v x y z" with optional colour; the caller reserved kVertexLineMax.
constexpr std::size_t kVertexLineMax = 160;
char* vertex_line(char* d, const float* p, const std::uint8_t* rgba) {
    d = put_char(d, 'v');
    for (int k = 0; k < 3; ++k) d = put_float(put_char(d, ' '), p[k]);
    if (rgba)
        for (int k = 0; k < 3; ++k) d = put_float(put_char(d, ' '), unit_of(rgba[k]));
    return put_char(d, '\n');
}

class ObjEncoder final : public Encoder {
public:
    const EncoderInfo& info() const override {
        static const EncoderInfo i{"obj", "Wavefront OBJ with MTL colours", {"obj"}, {}};
        return i;
    }

    EncodeResult encode(const Scene& scene, const EncodeOptions& options) const override {
        if (!options.variant.empty()) fail(EncodeErrorCode::UnknownVariant, "obj has no variant '" + options.variant + "'");
        Losses losses;
        const Parts parts = collect(scene, losses);

        bool use_mtl = false, alpha = false;
        for (const Part& p : parts.meshes) {
            const Mesh& m = *p.mesh;
            if (m.topology == Topology::Triangles && m.triangle_count() > 0) {
                use_mtl |= !m.groups.empty() || !(m.color == kDefaultColor);
            }
            for (std::size_t i = 3; i < m.colors.size(); i += 4) alpha |= m.colors[i] != 255;
        }
        if (alpha) losses.add("alpha", "vertex colour alpha is not stored (OBJ vertex colours are r g b)");
        for (const Line& l : parts.lines) use_mtl |= !(l.color == kDefaultLineColor) && l.points.size() >= 6;

        const std::string mtl_name = options.base_name + ".mtl";
        Pieces file;
        std::map<std::uint32_t, Color> materials;
        auto key = [](Color c) { return std::uint32_t(c.r) << 24 | std::uint32_t(c.g) << 16 | std::uint32_t(c.b) << 8 | c.a; };
        file.add("# cadcore\n");  // never an empty file: a scene without geometry still decodes
        if (use_mtl) file.add("mtllib " + mtl_name + "\n");

        std::optional<Color> current;        // the material of the last usemtl written
        std::uint64_t vbase = 0, nbase = 0;  // vertices and normals written so far
        for (const Part& p : parts.meshes) {
            const Mesh& m = *p.mesh;
            file.add("o " + line_safe(m.name, losses) + "\n");
            const auto& pos = p.positions();
            const std::size_t nv = m.vertex_count();
            const bool colored = has_vertex_colors(m);
            file.add(format_ranges(nv, 64, options.threads, [&](std::size_t b, std::size_t e, TextBuf& out) {
                for (std::size_t i = b; i < e; ++i) {
                    char* d = vertex_line(out.reserve(kVertexLineMax), &pos[i * 3], colored ? &m.colors[i * 4] : nullptr);
                    out.commit(d);
                }
            }));
            // A mesh without triangles is written as points: its vertices are all a reader can tell.
            const bool points = m.topology == Topology::Points || m.indices.empty();
            if (points && m.topology == Topology::Triangles && nv > 0) losses.add("topology", "a mesh without triangles is written as points and reads back as a point cloud");
            const bool normals = m.has_normals() && !points, per_triangle = !m.triangle_normals.empty();
            if (!m.normals.empty() && points) losses.add("point-normals", "the normals of point clouds are not stored (OBJ's p statement has no normal index)");
            const std::size_t nn = !normals ? 0 : per_triangle ? m.triangle_count() : nv;
            if (normals) {
                const auto& nrm = per_triangle ? p.triangle_normals() : p.normals();
                file.add(format_ranges(nn, 64, options.threads, [&](std::size_t b, std::size_t e, TextBuf& out) {
                    for (std::size_t i = b; i < e; ++i) {
                        char* d = put_text(out.reserve(kVertexLineMax), "vn");
                        for (int k = 0; k < 3; ++k) d = put_float(put_char(d, ' '), nrm[i * 3 + std::size_t(k)]);
                        out.commit(put_char(d, '\n'));
                    }
                }));
            }
            if (points) {
                constexpr std::size_t kPerLine = 16;
                file.add(format_ranges((nv + kPerLine - 1) / kPerLine, 200, options.threads, [&](std::size_t b, std::size_t e, TextBuf& out) {
                    for (std::size_t l = b; l < e; ++l) {
                        char* d = put_char(out.reserve(kPerLine * (kUintMax + 1) + 2), 'p');
                        for (std::size_t i = l * kPerLine; i < std::min(nv, (l + 1) * kPerLine); ++i) d = put_uint(put_char(d, ' '), vbase + i + 1);
                        out.commit(put_char(d, '\n'));
                    }
                }));
            } else {
                bool exact;
                const std::vector<Run> runs = colour_runs(m, exact);
                if (!exact) losses.add("groups", "overlapping or unordered face groups resolved to one colour per triangle");
                for (const Run& run : runs) {
                    if (use_mtl) {
                        file.add("usemtl " + material_name(run.color) + "\n");
                        materials[key(run.color)] = run.color;
                        current = run.color;
                    }
                    file.add(format_ranges(run.count, 64, options.threads, [&](std::size_t b, std::size_t e, TextBuf& out) {
                        for (std::size_t t = run.first + b; t < run.first + e; ++t) {
                            char* d = put_char(out.reserve(160), 'f');
                            for (std::size_t k = 0; k < 3; ++k) {
                                const std::uint64_t local = p.index(t, k);
                                d = put_uint(put_char(d, ' '), vbase + local + 1);
                                if (normals) d = put_uint(put_text(d, "//"), nbase + (per_triangle ? t : local) + 1);
                            }
                            out.commit(put_char(d, '\n'));
                        }
                    }));
                }
            }
            vbase += nv;
            nbase += nn;
        }

        // Polylines: each polyline's points as v lines, then its l statement.
        std::vector<std::uint64_t> line_first(parts.lines.size() + 1, vbase);
        std::size_t short_lines = 0;
        for (std::size_t i = 0; i < parts.lines.size(); ++i) {
            const std::size_t n = parts.lines[i].points.size() / 3;
            short_lines += n < 2;
            line_first[i + 1] = line_first[i] + (n < 2 ? 0 : n);
        }
        // Consecutive polylines of one colour form a range; a usemtl precedes it when the colour is not the current material's.
        for (std::size_t first = 0; first < parts.lines.size();) {
            std::size_t last = first + 1;
            while (last < parts.lines.size() && parts.lines[last].color == parts.lines[first].color) ++last;
            const Color color = parts.lines[first].color;
            if (use_mtl && !(color == current.value_or(kDefaultLineColor))) {
                file.add("usemtl " + material_name(color) + "\n");
                materials[key(color)] = color;
                current = color;
            }
            file.add(format_ranges(last - first, 128, options.threads, [&](std::size_t b, std::size_t e, TextBuf& out) {
                for (std::size_t i = first + b; i < first + e; ++i) {
                    const Line& l = parts.lines[i];
                    const std::size_t n = l.points.size() / 3;
                    if (n < 2) continue;
                    for (std::size_t k = 0; k < n; ++k) out.commit(vertex_line(out.reserve(kVertexLineMax), &l.points[k * 3], nullptr));
                    char* d = put_char(out.reserve(n * (kUintMax + 1) + 2), 'l');
                    for (std::size_t k = 0; k < n; ++k) d = put_uint(put_char(d, ' '), line_first[i] + k + 1);
                    out.commit(put_char(d, '\n'));
                }
            }));
            first = last;
        }
        if (short_lines) losses.add("polylines", std::to_string(short_lines) + " polylines with fewer than 2 points not stored");

        EncodeResult r;
        r.files.push_back({options.base_name + ".obj", file.finish(options.threads)});
        if (use_mtl) {
            TextBuf m(64 * materials.size());
            for (const auto& [k, c] : materials) {
                char* d = put_text(m.reserve(160), "newmtl " + material_name(c) + "\nKd");
                for (std::uint8_t v : {c.r, c.g, c.b}) d = put_float(put_char(d, ' '), unit_of(v));
                d = put_float(put_text(d, "\nd "), unit_of(c.a));
                m.commit(put_char(d, '\n'));
            }
            r.files.push_back({mtl_name, std::vector<std::uint8_t>(m.data(), m.data() + m.size())});
        }
        r.losses = losses.take();
        return r;
    }
};

}  // namespace

const Encoder& obj() {
    static const ObjEncoder e;
    return e;
}

}  // namespace cadcore::enc
