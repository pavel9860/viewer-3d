#include "codec/draco_encode.hpp"

#include <cmath>
#include <string>

#include "codec/draco/bitstream.hpp"
#include "codec/draco/constants.hpp"
#include "codec/draco/edgebreaker_encoder.hpp"
#include "codec/draco/octahedron.hpp"
#include "codec/draco/prediction.hpp"
#include "codec/draco/quantization.hpp"
#include "codec/draco/traversal.hpp"
#include "codec/draco/writer.hpp"

namespace cadcore::codec::draco {
namespace {

// The attribute entries in the order the decoder fills them: EdgeBreaker meshes in traversal order of the decoded
// table (one entry per table vertex), otherwise one entry per point in point order.
struct Entries {
    std::vector<std::uint32_t> point;  // entry -> point
    const CornerTable* table = nullptr;
    IVec data_to_corner, vertex_to_data;
};

// Integer values (nc per entry) with prediction `method` (PREDICTION_NONE, PREDICTION_DIFFERENCE, PARALLELOGRAM) and
// the wrap transform: the method header, the rANS-coded corrections, the transform parameters.
void write_integer(Writer& w, const Entries& e, const std::vector<std::int32_t>& values, int nc, int method) {
    const std::size_t n = values.size() / std::size_t(nc);
    std::vector<std::uint32_t> symbols(values.size());
    WrapTransform wrap;
    w.i8(method);
    if (method == PREDICTION_NONE) {
        for (std::size_t i = 0; i < values.size(); ++i) symbols[i] = zigzag(values[i]);
    } else {
        w.i8(TRANSFORM_WRAP);
        wrap.fit(values);
        std::vector<std::int32_t> pred(std::size_t(nc), 0);
        for (std::size_t p = 0; p < n; ++p) {
            const std::int32_t* own = values.data() + p * std::size_t(nc);
            if (p == 0) std::fill(pred.begin(), pred.end(), 0);
            else if (!(method == PARALLELOGRAM && parallelogram(*e.table, e.vertex_to_data, std::int32_t(p), e.data_to_corner[p], values.data(), nc, pred.data())))
                std::copy(own - nc, own, pred.begin());
            for (int c = 0; c < nc; ++c) symbols[p * std::size_t(nc) + std::size_t(c)] = zigzag(wrap.correction(pred[std::size_t(c)], own[c]));
        }
    }
    w.u8(1);  // compressed
    encode_symbols(w, symbols.data(), symbols.size(), nc);
    if (method != PREDICTION_NONE) {
        w.i32(wrap.min_value);
        w.i32(wrap.max_value);
    }
}

struct AttributeHeader {
    int type, data_type, components, normalized, seq;
};

}  // namespace

std::vector<std::uint8_t> encode(const EncodeInput& in, const EncodeSettings& settings, EncodeInfo* info) {
    if (!in.positions && in.num_points) bad("encoder input without positions");
    if (in.faces.size() % 3 != 0) bad("face list is not a multiple of three");
    if (settings.position_bits < 0 || settings.position_bits > 30) unsupported("position quantization bits out of range");
    if (settings.normal_bits != 0 && (settings.normal_bits < 2 || settings.normal_bits > 30)) unsupported("normal quantization bits out of range");
    if (in.num_points > std::uint32_t(INT32_MAX)) unsupported("more than 2^31 - 1 points");
    const bool mesh = !in.faces.empty();
    const bool edgebreaker = mesh && settings.method == Method::EdgeBreaker;
    Writer w;
    w.bytes(reinterpret_cast<const std::uint8_t*>("DRACO"), 5);
    w.u8(kMaxMajor);
    w.u8(kMaxMeshMinor);
    w.u8(mesh ? TRIANGULAR_MESH : POINT_CLOUD);
    w.u8(edgebreaker ? MESH_EDGEBREAKER_ENCODING : MESH_SEQUENTIAL_ENCODING);
    w.u16(0);  // flags: no metadata

    Entries e;
    EdgebreakerEncoding eb;
    Writer indices;  // sequential connectivity: written after the attributes are known (see below)
    if (edgebreaker) {
        eb = encode_edgebreaker_connectivity(w, in.faces, in.num_points);
        e.table = &eb.table;
        traverse_vertices(eb.table, TRAVERSAL_DEPTH_FIRST, std::size_t(eb.table.num_vertices()), e.data_to_corner, e.vertex_to_data);
        e.point.resize(e.data_to_corner.size());
        for (std::size_t i = 0; i < e.point.size(); ++i) e.point[i] = eb.vertex_point[std::size_t(eb.table.Vertex(e.data_to_corner[i]))];
        if (info) {
            info->face_source = std::move(eb.face_source);
            info->face_rotation = std::move(eb.face_rotation);
        }
    } else {
        if (mesh) {
            std::vector<std::uint32_t> deltas(in.faces.size());
            std::int64_t last = 0;
            for (std::size_t i = 0; i < in.faces.size(); ++i) {
                if (in.faces[i] >= in.num_points) bad("face index out of range");
                const std::int64_t d = std::int64_t(in.faces[i]) - last;
                deltas[i] = d < 0 ? std::uint32_t(-d) << 1 | 1u : std::uint32_t(d) << 1;
                last = in.faces[i];
            }
            encode_symbols(indices, deltas.data(), deltas.size(), 1);
        } else {
            w.i32(std::int32_t(in.num_points));
        }
        e.point.resize(in.num_points);
        for (std::uint32_t i = 0; i < in.num_points; ++i) e.point[i] = i;
    }
    const std::size_t n = e.point.size();
    const int predict = edgebreaker ? PARALLELOGRAM : PREDICTION_DIFFERENCE;

    std::vector<AttributeHeader> atts;
    atts.push_back({ATT_POSITION, DT_FLOAT32, 3, 0, settings.position_bits ? SEQ_QUANTIZATION : SEQ_GENERIC});
    if (in.normals) atts.push_back({ATT_NORMAL, DT_FLOAT32, 3, 0, settings.normal_bits ? SEQ_NORMALS : SEQ_GENERIC});
    if (in.colors) atts.push_back({ATT_COLOR, DT_UINT8, 4, 1, SEQ_INTEGER});

    Writer att;  // the attribute section
    std::swap(w, att);
    w.u8(1);  // one attribute decoder
    if (edgebreaker) {
        w.i8(-1);  // the position connectivity
        w.u8(MESH_VERTEX_ATTRIBUTE);
        w.u8(TRAVERSAL_DEPTH_FIRST);
    }
    w.varint(atts.size());
    for (std::size_t i = 0; i < atts.size(); ++i) {
        w.u8(std::uint32_t(atts[i].type));
        w.u8(std::uint32_t(atts[i].data_type));
        w.u8(std::uint32_t(atts[i].components));
        w.u8(std::uint32_t(atts[i].normalized));
        w.varint(i);  // unique id
    }
    for (const AttributeHeader& a : atts) w.u8(std::uint32_t(a.seq));

    auto raw_floats = [&](const float* src) {
        for (std::size_t i = 0; i < n; ++i)
            for (int c = 0; c < 3; ++c) w.f32(src[std::size_t(e.point[i]) * 3 + std::size_t(c)]);
    };
    // Values (all attributes), then the transform parameters (all attributes).
    std::vector<float> entry_positions(n * 3);
    for (std::size_t i = 0; i < n; ++i)
        for (int c = 0; c < 3; ++c) entry_positions[i * 3 + std::size_t(c)] = in.positions[std::size_t(e.point[i]) * 3 + std::size_t(c)];
    Quantization quant;
    if (settings.position_bits) {
        for (float v : entry_positions)
            if (!std::isfinite(v)) unsupported("non-finite position cannot be quantized");
        quant = Quantization::fit(entry_positions.data(), n, 3, settings.position_bits);
        if (!std::isfinite(quant.range)) unsupported("positions span more than the float range");
        std::vector<std::int32_t> q(n * 3);
        for (std::size_t i = 0; i < n * 3; ++i) q[i] = quant.quantize(entry_positions[i], int(i % 3));
        write_integer(w, e, q, 3, predict);
    } else {
        raw_floats(in.positions);
    }
    Octahedron oct;
    if (in.normals) {
        if (settings.normal_bits) {
            oct.set_bits(settings.normal_bits);
            std::vector<std::int32_t> st(n * 2);
            for (std::size_t i = 0; i < n; ++i) oct.from_vector(in.normals + std::size_t(e.point[i]) * 3, st[i * 2], st[i * 2 + 1]);
            write_integer(w, e, st, 2, PREDICTION_NONE);
        } else {
            raw_floats(in.normals);
        }
    }
    if (in.colors) {
        std::vector<std::int32_t> rgba(n * 4);
        for (std::size_t i = 0; i < n; ++i)
            for (int c = 0; c < 4; ++c) rgba[i * 4 + std::size_t(c)] = in.colors[std::size_t(e.point[i]) * 4 + std::size_t(c)];
        write_integer(w, e, rgba, 4, predict);
    }
    if (settings.position_bits) {
        for (float m : quant.min) w.f32(m);
        w.f32(quant.range);
        w.u8(std::uint32_t(settings.position_bits));
    }
    if (in.normals && settings.normal_bits) w.u8(std::uint32_t(settings.normal_bits));
    std::swap(w, att);
    if (mesh && !edgebreaker) {
        // Decoders refuse a face count whose indices could not fill the rest of the stream (3 bytes per face, the size of
        // uncompressed indices): compressed indices are written only when the stream is that long.
        const std::size_t nf = in.faces.size() / 3;
        w.varint(nf);
        w.varint(in.num_points);
        if (indices.out.size() + att.out.size() >= 3 * nf) {
            w.u8(SEQUENTIAL_COMPRESSED_INDICES);
            w.bytes(indices.out);
        } else {
            w.u8(SEQUENTIAL_UNCOMPRESSED_INDICES);
            for (std::uint32_t i : in.faces) {
                if (in.num_points < 256) w.u8(i);
                else if (in.num_points < (1u << 16)) w.u16(i);
                else if (in.num_points < (1u << 21)) w.varint(i);
                else w.u32(i);
            }
        }
    }
    w.bytes(att.out);
    return std::move(w.out);
}

}  // namespace cadcore::codec::draco
