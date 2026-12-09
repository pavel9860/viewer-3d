// OFF encoder — ASCII and "OFF BINARY". The rules are the ones src/formats/off.cpp reads.
//
// Keyword [C][N]OFF (C: per-vertex colour, N: per-vertex normal), then "nv nf 0".
// ASCII: one vertex per line "x y z [nx ny nz] [r g b a]", one face per line "3 i j k [r g b a]";
//   colours are 0..1 floats (c / 255), which read back as c; floats are the shortest decimal text that
//   reads back as the same float.
// Binary: "OFF BINARY" line, big-endian i32 nv nf ne, f32 vertex data, faces as i32 3, 3 * i32,
//   i32 k (0 or 4), k * f32 colour.
// OFF holds one vertex list: every mesh is merged into it (merge() in common.hpp); face colours are one
// per triangle. There is no edge or point marker: polylines are not stored, a point cloud is vertices
// without faces.
// Not storable, returned as losses: tree and transforms (applied), mesh boundaries and names, face-group ranges
// between equal colours, polylines.
#include "core/parallel.hpp"
#include "encode/common.hpp"
#include "encode/encoders.hpp"

namespace cadcore::enc {
namespace {

class OffEncoder final : public Encoder {
public:
    const EncoderInfo& info() const override {
        static const EncoderInfo i{"off", "Object File Format (Geomview)", {"off"}, {"ascii", "binary"}};
        return i;
    }

    EncodeResult encode(const Scene& scene, const EncodeOptions& options) const override {
        bool binary;
        if (options.variant.empty() || options.variant == "ascii") binary = false;
        else if (options.variant == "binary") binary = true;
        else fail(EncodeErrorCode::UnknownVariant, "off has no variant '" + options.variant + "'");

        Losses losses;
        const Parts parts = collect(scene, losses);
        const Merged m = merge(parts, losses, options.threads);
        if (!m.lines.empty()) losses.add("polylines", std::to_string(m.lines.size()) + " polylines not stored (OFF has no edge list)");

        const std::size_t nv = m.xyz.size() / 3, nf = m.indices.size() / 3;
        if (nv > 0x7FFFFFFFull || nf > 0x7FFFFFFFull) fail(EncodeErrorCode::Unsupported, "more than 2^31 - 1 vertices or faces");
        const bool normals = !m.normals.empty(), vcolor = !m.rgba.empty(), fcolor = !m.face_colors.empty();
        const float* const mx = m.xyz.data();
        const float* const mnorm = m.normals.data();
        const std::uint8_t* const mrgba = m.rgba.data();
        const std::uint32_t* const midx = m.indices.data();
        std::string keyword = std::string(vcolor ? "C" : "") + (normals ? "N" : "") + "OFF";

        EncodeResult r;
        if (binary) {
            // 12 + normals + colours bytes per vertex; per face 4 + 12 + 4 + (4 floats with a colour)
            const std::size_t vrec = 12 + (normals ? 12 : 0) + (vcolor ? 16 : 0), frec = 20 + (fcolor ? 16 : 0);
            const std::string head = keyword + " BINARY\n";
            Bytes out(head.size() + 12 + nv * vrec + nf * frec);
            std::uint8_t* q = put_bytes(out.data(), head);
            q = BE::u32(q, std::uint32_t(nv));
            q = BE::u32(q, std::uint32_t(nf));
            q = BE::u32(q, 0);
            std::uint8_t* const vbase = q;
            std::uint8_t* const fbase = vbase + nv * vrec;
            parallel_for(nv, kGrain, options.threads, [&](std::size_t b, std::size_t e) {
                std::uint8_t* p = vbase + b * vrec;
                for (std::size_t i = b; i < e; ++i) {
                    for (int k = 0; k < 3; ++k) p = BE::f32(p, mx[i * 3 + std::size_t(k)]);
                    if (normals)
                        for (int k = 0; k < 3; ++k) p = BE::f32(p, mnorm[i * 3 + std::size_t(k)]);
                    if (vcolor)
                        for (int k = 0; k < 4; ++k) p = BE::f32(p, unit_of(mrgba[i * 4 + std::size_t(k)]));
                }
            });
            parallel_for(nf, kGrain, options.threads, [&](std::size_t b, std::size_t e) {
                std::uint8_t* p = fbase + b * frec;
                for (std::size_t t = b; t < e; ++t) {
                    p = BE::u32(p, 3);
                    for (int k = 0; k < 3; ++k) p = BE::u32(p, midx[t * 3 + std::size_t(k)]);
                    if (fcolor) {
                        const Color c = m.face_colors[t];
                        p = BE::u32(p, 4);
                        for (std::uint8_t v : {c.r, c.g, c.b, c.a}) p = BE::f32(p, unit_of(v));
                    } else {
                        p = BE::u32(p, 0);
                    }
                }
            });
            r.files.push_back({options.base_name + ".off", std::move(out)});
        } else {
            Pieces file;
            {
                TextBuf head(64);
                char* d = put_text(head.reserve(64), keyword + "\n");
                d = put_uint(d, nv);
                d = put_char(d, ' ');
                d = put_uint(d, nf);
                head.commit(put_text(d, " 0\n"));
                file.add(std::move(head));
            }
            file.add(format_ranges(nv, 80, options.threads, [&](std::size_t b, std::size_t e, TextBuf& out) {
                for (std::size_t i = b; i < e; ++i) {
                    char* d = put_float(out.reserve(320), mx[i * 3]);
                    for (int k = 1; k < 3; ++k) d = put_float(put_char(d, ' '), mx[i * 3 + std::size_t(k)]);
                    if (normals)
                        for (int k = 0; k < 3; ++k) d = put_float(put_char(d, ' '), mnorm[i * 3 + std::size_t(k)]);
                    if (vcolor)
                        for (int k = 0; k < 4; ++k) d = put_float(put_char(d, ' '), unit_of(mrgba[i * 4 + std::size_t(k)]));
                    out.commit(put_char(d, '\n'));
                }
            }));
            file.add(format_ranges(nf, 40, options.threads, [&](std::size_t b, std::size_t e, TextBuf& out) {
                for (std::size_t t = b; t < e; ++t) {
                    char* d = put_char(out.reserve(200), '3');
                    for (int k = 0; k < 3; ++k) d = put_uint(put_char(d, ' '), midx[t * 3 + std::size_t(k)]);
                    if (fcolor) {
                        const Color c = m.face_colors[t];
                        for (std::uint8_t v : {c.r, c.g, c.b, c.a}) d = put_float(put_char(d, ' '), unit_of(v));
                    }
                    out.commit(put_char(d, '\n'));
                }
            }));
            r.files.push_back({options.base_name + ".off", file.finish(options.threads)});
        }
        r.losses = losses.take();
        return r;
    }
};

}  // namespace

const Encoder& off() {
    static const OffEncoder e;
    return e;
}

}  // namespace cadcore::enc
