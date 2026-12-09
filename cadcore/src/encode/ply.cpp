// PLY encoder — ascii, binary_little_endian, binary_big_endian. The rules are the ones src/formats/ply.cpp reads.
//
// Header "ply", "format <kind> 1.0", a comment, then the elements:
//   vertex: float x y z, [float nx ny nz], [uchar red green blue alpha]
//   face:   list uchar uint vertex_indices, [uchar red green blue alpha]    (all triangles)
//   edge:   int vertex1 vertex2, [uchar red green blue alpha]               (polylines, one edge per segment)
// Binary values are IEEE-754 floats and unsigned/signed integers in the stated byte order, so
// positions, normals and colours are stored exactly. ASCII floats are the shortest decimal text that
// reads back as the same float.
// PLY holds one vertex list: every mesh is merged into it (see merge() in common.hpp), face colours are one
// per triangle (face groups become runs of equal colour). Polyline points that are not already a vertex
// (bit-identical position) are appended as extra vertices.
// Not storable, returned as losses: tree and transforms (applied), mesh boundaries and names, face-group
// ranges between equal colours, polylines longer than one segment (split), single-point polylines.
#include <unordered_map>

#include "core/parallel.hpp"

#include "encode/common.hpp"
#include "encode/encoders.hpp"

namespace cadcore::enc {
namespace {

enum class Enc { Ascii, LE, BE };

// What the records of the three elements hold.
struct Layout {
    bool normals, vcolor, fcolor, ecolor;
    const Merged& m;
    const std::vector<std::uint32_t>& edges;
    const std::vector<Color>& edge_colors;
};

// Binary body, written in place in parallel: vertices, faces, edges.
template <class Order>
void write_binary(const Layout& L, std::uint8_t* base, unsigned threads) {
    const Merged& m = L.m;
    const float* const mx = m.xyz.data();  // raw pointers: the loops write through byte pointers, which would make the compiler reload the arrays
    const float* const mnorm = m.normals.data();
    const std::uint8_t* const mrgba = m.rgba.data();
    const std::uint32_t* const midx = m.indices.data();
    const std::size_t nv = m.xyz.size() / 3, nf = m.indices.size() / 3, ne = L.edges.size() / 2;
    const std::size_t vrec = 12 + (L.normals ? 12 : 0) + (L.vcolor ? 4 : 0);
    const std::size_t frec = 13 + (L.fcolor ? 4 : 0);
    const std::size_t erec = 8 + (L.ecolor ? 4 : 0);
    std::uint8_t* faces = base + nv * vrec;
    std::uint8_t* edges = faces + (m.points_only ? 0 : nf * frec);
    parallel_for(nv, kGrain, threads, [&](std::size_t b, std::size_t e) {
        std::uint8_t* q = base + b * vrec;
        for (std::size_t i = b; i < e; ++i) {
            for (int k = 0; k < 3; ++k) q = Order::f32(q, mx[i * 3 + std::size_t(k)]);
            if (L.normals)
                for (int k = 0; k < 3; ++k) q = Order::f32(q, mnorm[i * 3 + std::size_t(k)]);
            if (L.vcolor) { std::memcpy(q, &mrgba[i * 4], 4); q += 4; }
        }
    });
    if (!m.points_only)
        parallel_for(nf, kGrain, threads, [&](std::size_t b, std::size_t e) {
            std::uint8_t* q = faces + b * frec;
            for (std::size_t t = b; t < e; ++t) {
                *q++ = 3;
                for (int k = 0; k < 3; ++k) q = Order::u32(q, midx[t * 3 + std::size_t(k)]);
                if (L.fcolor) { std::memcpy(q, &m.face_colors[t], 4); q += 4; }
            }
        });
    parallel_for(ne, kGrain, threads, [&](std::size_t b, std::size_t e) {
        std::uint8_t* q = edges + b * erec;
        for (std::size_t i = b; i < e; ++i) {
            q = Order::u32(q, L.edges[i * 2]);
            q = Order::u32(q, L.edges[i * 2 + 1]);
            if (L.ecolor) { std::memcpy(q, &L.edge_colors[i], 4); q += 4; }
        }
    });
}

void write_ascii(const Layout& L, Pieces& file, unsigned threads) {
    const Merged& m = L.m;
    const float* const mx = m.xyz.data();  // raw pointers: the loops write through byte pointers, which would make the compiler reload the arrays
    const float* const mnorm = m.normals.data();
    const std::uint8_t* const mrgba = m.rgba.data();
    const std::uint32_t* const midx = m.indices.data();
    const std::size_t nv = m.xyz.size() / 3, nf = m.indices.size() / 3, ne = L.edges.size() / 2;
    file.add(format_ranges(nv, 80, threads, [&](std::size_t b, std::size_t e, TextBuf& out) {
        for (std::size_t i = b; i < e; ++i) {
            char* d = out.reserve(200);
            d = put_float(d, mx[i * 3]);
            for (int k = 1; k < 3; ++k) d = put_float(put_char(d, ' '), mx[i * 3 + std::size_t(k)]);
            if (L.normals)
                for (int k = 0; k < 3; ++k) d = put_float(put_char(d, ' '), mnorm[i * 3 + std::size_t(k)]);
            if (L.vcolor)
                for (int k = 0; k < 4; ++k) d = put_uint(put_char(d, ' '), mrgba[i * 4 + std::size_t(k)]);
            out.commit(put_char(d, '\n'));
        }
    }));
    if (!m.points_only)
        file.add(format_ranges(nf, 40, threads, [&](std::size_t b, std::size_t e, TextBuf& out) {
            for (std::size_t t = b; t < e; ++t) {
                char* d = put_char(out.reserve(120), '3');
                for (int k = 0; k < 3; ++k) d = put_uint(put_char(d, ' '), midx[t * 3 + std::size_t(k)]);
                if (L.fcolor) {
                    const Color c = m.face_colors[t];
                    for (std::uint8_t v : {c.r, c.g, c.b, c.a}) d = put_uint(put_char(d, ' '), v);
                }
                out.commit(put_char(d, '\n'));
            }
        }));
    file.add(format_ranges(ne, 40, threads, [&](std::size_t b, std::size_t e, TextBuf& out) {
        for (std::size_t i = b; i < e; ++i) {
            char* d = put_uint(out.reserve(120), L.edges[i * 2]);
            d = put_uint(put_char(d, ' '), L.edges[i * 2 + 1]);
            if (L.ecolor) {
                const Color c = L.edge_colors[i];
                for (std::uint8_t v : {c.r, c.g, c.b, c.a}) d = put_uint(put_char(d, ' '), v);
            }
            out.commit(put_char(d, '\n'));
        }
    }));
}

struct Key {
    std::uint32_t b[3];
    bool operator==(const Key&) const = default;
};
struct KeyHash {
    std::size_t operator()(const Key& k) const { return std::size_t(k.b[0]) * 73856093u ^ std::size_t(k.b[1]) * 19349663u ^ std::size_t(k.b[2]) * 83492791u; }
};
Key key_of(const float* p) {
    Key k;
    std::memcpy(k.b, p, 12);
    return k;
}

class PlyEncoder final : public Encoder {
public:
    const EncoderInfo& info() const override {
        static const EncoderInfo i{"ply", "Polygon File Format (Stanford)", {"ply"}, {"binary-le", "binary-be", "ascii"}};
        return i;
    }

    EncodeResult encode(const Scene& scene, const EncodeOptions& options) const override {
        Enc enc;
        if (options.variant.empty() || options.variant == "binary-le") enc = Enc::LE;
        else if (options.variant == "binary-be") enc = Enc::BE;
        else if (options.variant == "ascii") enc = Enc::Ascii;
        else fail(EncodeErrorCode::UnknownVariant, "ply has no variant '" + options.variant + "'");

        Losses losses;
        const Parts parts = collect(scene, losses);
        Merged m = merge(parts, losses, options.threads);

        // Polyline segments as vertex pairs; points that are not vertices yet are appended.
        std::vector<std::uint32_t> edges;
        std::vector<Color> edge_colors;
        std::size_t split = 0, dropped = 0;
        if (!m.lines.empty()) {
            std::unordered_map<Key, std::uint32_t, KeyHash> at;
            // Edges end at vertices that triangles use or at appended vertices: the decoder takes a vertex only an edge
            // uses for a polyline point, so a point or an unused vertex of the scene must not be shared with an edge.
            std::vector<char> used(m.xyz.size() / 3, 0);
            for (std::uint32_t i : m.indices) used[i] = 1;
            for (std::size_t i = 0; i < used.size(); ++i)
                if (used[i]) at.emplace(key_of(&m.xyz[i * 3]), std::uint32_t(i));
            for (const Line& l : m.lines) {
                const std::size_t n = l.points.size() / 3;
                if (n < 2) { ++dropped; continue; }
                split += n > 2;
                std::vector<std::uint32_t> ids;
                for (std::size_t i = 0; i < n; ++i) {
                    const Key k = key_of(&l.points[i * 3]);
                    auto it = at.find(k);
                    if (it == at.end()) {
                        const auto id = std::uint32_t(m.xyz.size() / 3);
                        m.xyz.edit().insert(m.xyz.edit().end(), &l.points[i * 3], &l.points[i * 3] + 3);
                        if (!m.normals.empty()) m.normals.edit().insert(m.normals.edit().end(), {0.0f, 0.0f, 0.0f});
                        if (!m.rgba.empty()) m.rgba.edit().insert(m.rgba.edit().end(), {l.color.r, l.color.g, l.color.b, l.color.a});
                        it = at.emplace(k, id).first;
                    }
                    ids.push_back(it->second);
                }
                for (std::size_t i = 0; i + 1 < n; ++i) {
                    edges.insert(edges.end(), {ids[i], ids[i + 1]});
                    edge_colors.push_back(l.color);
                }
            }
        }
        if (split) losses.add("polylines", std::to_string(split) + " polylines longer than one segment were split into 2-point edges");
        if (dropped) losses.add("polylines", std::to_string(dropped) + " polylines with fewer than 2 points not stored");
        bool edge_color = false;
        for (const Color& c : edge_colors) edge_color |= !(c == kDefaultLineColor);

        const std::size_t nv = m.xyz.size() / 3, nf = m.indices.size() / 3, ne = edges.size() / 2;
        if (nv > 0xFFFFFFFFull) fail(EncodeErrorCode::Unsupported, "more than 2^32 - 1 vertices");
        const bool normals = !m.normals.empty(), vcolor = !m.rgba.empty(), fcolor = !m.face_colors.empty();

        std::string h = "ply\nformat ";
        h += enc == Enc::Ascii ? "ascii" : enc == Enc::LE ? "binary_little_endian" : "binary_big_endian";
        h += " 1.0\ncomment cadcore\nelement vertex " + std::to_string(nv) + "\nproperty float x\nproperty float y\nproperty float z\n";
        if (normals) h += "property float nx\nproperty float ny\nproperty float nz\n";
        if (vcolor) h += "property uchar red\nproperty uchar green\nproperty uchar blue\nproperty uchar alpha\n";
        if (!m.points_only) {
            h += "element face " + std::to_string(nf) + "\nproperty list uchar uint vertex_indices\n";
            if (fcolor) h += "property uchar red\nproperty uchar green\nproperty uchar blue\nproperty uchar alpha\n";
        }
        if (ne) {
            h += "element edge " + std::to_string(ne) + "\nproperty int vertex1\nproperty int vertex2\n";
            if (edge_color) h += "property uchar red\nproperty uchar green\nproperty uchar blue\nproperty uchar alpha\n";
        }
        h += "end_header\n";

        const Layout layout{normals, vcolor, fcolor, edge_color, m, edges, edge_colors};
        EncodeResult r;
        if (enc == Enc::Ascii) {
            Pieces file;
            file.add(h);
            write_ascii(layout, file, options.threads);
            r.files.push_back({options.base_name + ".ply", file.finish(options.threads)});
        } else {
            const std::size_t body = nv * (12 + (normals ? 12 : 0) + (vcolor ? 4 : 0)) + (m.points_only ? 0 : nf * (13 + (fcolor ? 4 : 0))) + ne * (8 + (edge_color ? 4 : 0));
            Bytes out(h.size() + body);
            put_bytes(out.data(), h);
            if (enc == Enc::LE) write_binary<LE>(layout, out.data() + h.size(), options.threads);
            else write_binary<BE>(layout, out.data() + h.size(), options.threads);
            r.files.push_back({options.base_name + ".ply", std::move(out)});
        }
        r.losses = losses.take();
        return r;
    }
};

}  // namespace

const Encoder& ply() {
    static const PlyEncoder e;
    return e;
}

}  // namespace cadcore::enc
