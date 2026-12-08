// The constant tables of RFC 1951 shared by the decoder (inflate.cpp) and the encoder (deflate.cpp).
#pragma once

#include <array>
#include <cstdint>

namespace cadcore::codec::deflate_tables {

// Extra bits of the length codes 257..285 and of the distance codes 0..29 (3.2.5).
inline constexpr std::array<std::uint8_t, 29> kLenExtra = {0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0};
inline constexpr std::array<std::uint8_t, 30> kDistExtra = {0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13};

// Each code starts where the previous one's range ends: base = previous base + 2^(previous extra bits); lengths start at 3,
// distances at 1. The last length code is the single length 258 (it overlaps code 284, which ends at 257 by convention).
template <std::size_t N> constexpr std::array<std::uint16_t, N> bases(const std::array<std::uint8_t, N>& extra, std::uint16_t first) {
    std::array<std::uint16_t, N> b{};
    b[0] = first;
    for (std::size_t i = 1; i < N; ++i) b[i] = std::uint16_t(b[i - 1] + (1u << extra[i - 1]));
    return b;
}
inline constexpr std::array<std::uint16_t, 29> kLenBase = [] {
    auto b = bases(kLenExtra, 3);
    b[28] = 258;
    return b;
}();
inline constexpr std::array<std::uint16_t, 30> kDistBase = bases(kDistExtra, 1);
// The order in which the code length code's lengths are stored in a dynamic block header (3.2.7).
inline constexpr std::uint8_t kCodeLengthOrder[19] = {16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15};

}  // namespace cadcore::codec::deflate_tables
