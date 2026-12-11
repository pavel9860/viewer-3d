// CGMGeom stream writer, varint dialect as written by V5R19 (the newest varint release; research/cgm/ENCODER_PLAN.md).
//
//   stream   u8 1 (little-endian), u32 length of the rest, u32 n, version[n], i16 3, varint record count, varint 0
//            (no root ids), 17 00, directory, records, trailer
//   directory  e5 0d 06 01 00 u32 level u32 size (bytes of the records)
//   record   e5 0d u8 flags u16 type u32 length u32 id body[length]; body = varint n, n varint references, payload
//   trailer  varint 0, varint highest id, 83 80 80 80, u32 g2, 7 f64 model tolerances, varint 18, varint 21,
//            GUID (4 u32be), varint 3399, 00 00, 80 80
// The reader is formats/catia/cgm.cpp (frame) and cgm_model.cpp; the fields it skips are written as V5R19 writes them
// in the corpus (the plan lists which values are copied, not derived).
#pragma once

#include <array>
#include <cstdint>
#include <string>
#include <vector>

namespace cadcore::enc::catpart {

using Bytes = std::vector<std::uint8_t>;

// Payload builder (little-endian fixed-width fields, CGM varints).
struct Payload {
    Bytes b;
    void varint(std::uint32_t v);
    void u8(std::uint8_t v) { b.push_back(v); }
    void i16(std::int16_t v);
    void i32(std::int32_t v);
    void u32(std::uint32_t v) { i32(std::int32_t(v)); }
    void f64(double v);
    void f64s(const double* p, std::size_t n) { for (std::size_t i = 0; i < n; ++i) f64(p[i]); }
    void zeros(std::size_t n) { b.insert(b.end(), n, 0); }
};

struct Record {
    std::uint32_t id = 0;
    std::uint16_t type = 0;
    std::uint8_t flags = 0x03;  // 0x03 on all record types of the V5R19 corpus; bodies (500) 0x13
    std::vector<std::uint32_t> refs;
    Payload payload;
};

struct StreamOptions {
    std::string version = "  V5R19-JMA:112007";  // the version string of the V5R19 streams of the corpus
    std::uint32_t level = 81;                    // directory level of the V5R19 streams without root ids
    std::array<std::uint32_t, 4> guid{0, 0x970, 0x40179a39, 0x218f};  // model GUID in the trailer (u32 parts)
};

// The value V5R19 writes after the bodies' u32 0 and as the trailer's next-to-last varint (3399 in most corpus streams).
inline constexpr std::uint16_t kBodyTag = 0x0d47;

// The CGMGeom stream of `records` (ids unique and non-zero; references resolve to them). Throws EncodeError(InvalidScene)
// otherwise.
Bytes write_stream(const std::vector<Record>& records, const StreamOptions& options = {});

}  // namespace cadcore::enc::catpart
