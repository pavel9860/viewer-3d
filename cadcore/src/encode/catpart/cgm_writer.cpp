#include "encode/catpart/cgm_writer.hpp"

#include <cstring>
#include <unordered_set>

#include "encode/common.hpp"

namespace cadcore::enc::catpart {
namespace {

void put_u32le(Bytes& b, std::uint32_t v) {
    for (int k = 0; k < 4; ++k) b.push_back(std::uint8_t(v >> (8 * k)));
}
void put_u32be(Bytes& b, std::uint32_t v) {
    for (int k = 3; k >= 0; --k) b.push_back(std::uint8_t(v >> (8 * k)));
}

// The trailer's seven f64 (model tolerances and limits): the values of the V5R19 streams of the corpus at their normal
// scale (resolution 0.001, model size 1e6, ...); not derived from the model.
constexpr double kTolerances[7] = {0.001, 0.0, 1.0e6, 0.001, 1.0e7, 0.0087266462599716477, 1.0e-4};

}  // namespace

void Payload::varint(std::uint32_t v) {
    if (v < 0x80) { b.push_back(std::uint8_t(0x80 | v)); return; }
    std::uint8_t tag = 0;
    for (int j = 0; j < 4; ++j)
        if (v >> (8 * j) & 0xff) tag |= std::uint8_t(1u << (3 + j));
    b.push_back(tag);
    for (int j = 0; j < 4; ++j)
        if (v >> (8 * j) & 0xff) b.push_back(std::uint8_t(v >> (8 * j)));
}
void Payload::i16(std::int16_t v) { b.push_back(std::uint8_t(v)); b.push_back(std::uint8_t(std::uint16_t(v) >> 8)); }
void Payload::i32(std::int32_t v) { put_u32le(b, std::uint32_t(v)); }
void Payload::f64(double v) {
    std::uint64_t x;
    std::memcpy(&x, &v, 8);
    for (int k = 0; k < 8; ++k) b.push_back(std::uint8_t(x >> (8 * k)));
}

Bytes write_stream(const std::vector<Record>& records, const StreamOptions& o) {
    std::unordered_set<std::uint32_t> ids;
    std::uint32_t top = 0;
    for (const Record& r : records) {
        if (r.id == 0 || !ids.insert(r.id).second) fail(EncodeErrorCode::InvalidScene, "CGM record id 0 or repeated: " + std::to_string(r.id));
        top = std::max(top, r.id);
    }
    for (const Record& r : records)
        for (std::uint32_t x : r.refs)
            if (!ids.count(x)) fail(EncodeErrorCode::InvalidScene, "CGM record " + std::to_string(r.id) + " references a missing record " + std::to_string(x));

    Bytes recs;
    for (const Record& r : records) {
        Payload body;
        body.varint(std::uint32_t(r.refs.size()));
        for (std::uint32_t x : r.refs) body.varint(x);
        body.b.insert(body.b.end(), r.payload.b.begin(), r.payload.b.end());
        recs.insert(recs.end(), {0xe5, 0x0d, r.flags, std::uint8_t(r.type), std::uint8_t(r.type >> 8)});
        put_u32le(recs, std::uint32_t(body.b.size()));
        put_u32le(recs, r.id);
        recs.insert(recs.end(), body.b.begin(), body.b.end());
    }

    Payload head;
    head.i16(3);
    head.varint(std::uint32_t(records.size()));
    head.varint(0);
    head.b.insert(head.b.end(), {0x17, 0x00, 0xe5, 0x0d, 0x06, 0x01, 0x00});
    put_u32le(head.b, o.level);
    put_u32le(head.b, std::uint32_t(recs.size()));

    Payload tail;
    tail.varint(0);
    tail.varint(top);
    tail.b.insert(tail.b.end(), {0x83, 0x80, 0x80, 0x80});
    put_u32le(tail.b, o.guid[2]);
    for (double t : kTolerances) tail.f64(t);
    tail.varint(18);
    tail.varint(21);
    for (std::uint32_t g : o.guid) put_u32be(tail.b, g);
    tail.varint(kBodyTag);
    tail.b.insert(tail.b.end(), {0x00, 0x00, 0x80, 0x80});

    Bytes out{0x01, 0, 0, 0, 0};
    put_u32le(out, std::uint32_t(o.version.size()));
    out.insert(out.end(), o.version.begin(), o.version.end());
    out.insert(out.end(), head.b.begin(), head.b.end());
    out.insert(out.end(), recs.begin(), recs.end());
    out.insert(out.end(), tail.b.begin(), tail.b.end());
    const auto rest = std::uint32_t(out.size() - 5);
    for (int k = 0; k < 4; ++k) out[1 + std::size_t(k)] = std::uint8_t(rest >> (8 * k));
    return out;
}

}  // namespace cadcore::enc::catpart
