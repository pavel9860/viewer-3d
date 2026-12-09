// Draco byte/bit output and entropy encoders: the inverses of bitstream.hpp (Stream, rABS BitDecoder,
// decode_symbols). Same wire facts: little-endian values, LEB128 varints, bit runs least-significant bit first
// ending on a whole byte, rANS / rABS buffers written so that the decoder reads them from their end.
#pragma once

#include <cstdint>
#include <cstring>
#include <vector>

#include "cadcore/encode.hpp"

namespace cadcore::codec::draco {

class Writer {
public:
    Bytes out;

    void u8(std::uint32_t v) { out.push_back(std::uint8_t(v)); }
    void i8(std::int32_t v) { out.push_back(std::uint8_t(std::int8_t(v))); }
    void u16(std::uint32_t v) { put(std::uint16_t(v)); }
    void u32(std::uint32_t v) { put(v); }
    void i32(std::int32_t v) { put(v); }
    void f32(float v) { put(v); }
    void varint(std::uint64_t v) {
        do {
            const std::uint8_t b = std::uint8_t(v & 0x7f);
            v >>= 7;
            out.push_back(std::uint8_t(b | (v ? 0x80 : 0)));
        } while (v);
    }
    void bytes(const std::uint8_t* d, std::size_t n) { out.insert(out.end(), d, d + n); }
    template <class V> void bytes(const V& d) { out.insert(out.end(), d.begin(), d.end()); }

private:
    template <class T> void put(T v) {
        std::uint8_t b[sizeof(T)];
        std::memcpy(b, &v, sizeof(T));  // the hosts are little-endian, as the decoder assumes
        out.insert(out.end(), b, b + sizeof(T));
    }
};

// Bits least-significant first into whole bytes (the decoder's bit runs and BitSpan).
class BitWriter {
public:
    void bits(std::uint32_t value, int n) {
        for (int i = 0; i < n; ++i, ++count_) {
            if ((count_ & 7) == 0) bytes_.push_back(0);
            bytes_.back() |= std::uint8_t(((value >> i) & 1u) << (count_ & 7));
        }
    }
    const std::vector<std::uint8_t>& bytes() const { return bytes_; }

private:
    std::vector<std::uint8_t> bytes_;
    std::uint64_t count_ = 0;
};

// Binary rABS encoder ("RAnsBitEncoder"): collects bits, finish() writes prob_zero, the size and the data so that
// BitDecoder returns the bits in the order they were added.
class BitEncoder {
public:
    void add(bool bit) { bits_.push_back(bit); }
    void finish(Writer& w) const;

private:
    std::vector<bool> bits_;
};

// The inverse of decode_symbols: `values` as num_components-tuples, written with the raw rANS scheme when they fit
// its alphabet and with the tagged scheme otherwise. Writes nothing for no values (the decoder reads nothing then).
void encode_symbols(Writer& w, const std::uint32_t* values, std::size_t num_values, int num_components);

}  // namespace cadcore::codec::draco
