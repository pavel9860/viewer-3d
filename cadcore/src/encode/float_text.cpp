// Shortest round-trip decimal text of a float32, byte for byte the text of std::to_chars(first, last, value)
// (libstdc++ takes about 60 ns per float; the text encoders format several floats per vertex).
//
// Digits: Schubfach (R. Giulietti, "The Schubfach way to render doubles", 2020), written from the paper's
// construction. A float is v = c * 2^q (c < 2^24). Its rounding interval (the reals that read back as v) is
// [v - 2^(q-1), v + 2^(q-1)] with the ends inside only when c is even (round to nearest even); below a power of
// two the lower half is a quarter wide. Scaled by 4 * 10^-k, with k = floor(log10(2^q)) so the interval is 1 to 10
// units of 10^k wide, the ends are vbl and vbr and v is vb. They are computed as integers rounded to odd from the
// exact rational with a 64-bit approximation g of 10^-k (rounded up, normalised), which the paper proves enough for
// 24-bit significands. The shortest decimal in the interval is then: one digit shorter if a multiple of 10 lies
// inside (and only one does), else the integer s or s+1 (the one inside, or the closer, ties to even).
//
// Layout (the C++ rule for to_chars without a format): the fixed or the scientific form ("d.ddde+XX", at least two
// exponent digits), whichever has fewer characters, fixed on a tie; an integer in fixed form is written exactly (as
// long as the shortest digits padded with zeros, and closer). Checked against std::to_chars on all 2^32 floats.
#include <array>
#include <cstring>

#include "encode/common.hpp"

namespace cadcore::enc {
namespace {

// floor(q * log10(2)), floor(log10(3/4 * 2^q)) and floor(e * log2(10)) by fixed-point multiplication; exact for the
// exponents of floats.
constexpr int flog10pow2(int q) { return int((std::int64_t(q) * 661971961083LL) >> 41); }
constexpr int flog10threeQuartersPow2(int q) { return int((std::int64_t(q) * 661971961083LL - 274743187321LL) >> 41); }
constexpr int flog2pow10(int e) { return int((std::int64_t(e) * 913124641741LL) >> 38); }

__extension__ typedef unsigned __int128 u128;

constexpr int kMinPow = -31, kMaxPow = 45;  // 10^j for j = -k over the float exponent range

// 256-bit unsigned integer, little-endian 32-bit limbs: just enough for floor(2^n / 5^j).
struct Big {
    std::array<std::uint32_t, 8> w{};
    constexpr void set_bit(int n) { w[std::size_t(n / 32)] |= 1u << (n % 32); }
    constexpr void div_small(std::uint32_t d) {
        std::uint64_t rem = 0;
        for (int i = 7; i >= 0; --i) {
            const std::uint64_t cur = rem << 32 | w[std::size_t(i)];
            w[std::size_t(i)] = std::uint32_t(cur / d);
            rem = cur % d;
        }
    }
    constexpr std::uint64_t low64() const { return std::uint64_t(w[1]) << 32 | w[0]; }
};

// g(j) = floor(10^j * 2^-m) + 1 with m = flog2pow10(j) - 63, so that 2^63 <= g < 2^64 + 1.
constexpr std::uint64_t compute_g(int j) {
    const int m = flog2pow10(j) - 63;
    if (j >= 0) {
        u128 p = 1;
        for (int i = 0; i < j; ++i) p *= 5;  // 5^45 < 2^105
        const int shift = j - m;              // 10^j * 2^-m = 5^j * 2^(j-m)
        p = shift >= 0 ? p << shift : p >> -shift;
        return std::uint64_t(p) + 1;
    }
    Big b;  // 10^j * 2^-m = 2^(j-m) / 5^-j
    b.set_bit(j - m);
    for (int i = 0; i < -j; ++i) b.div_small(5);
    return b.low64() + 1;
}

constexpr auto kG = [] {
    std::array<std::uint64_t, kMaxPow - kMinPow + 1> t{};
    for (int j = kMinPow; j <= kMaxPow; ++j) t[std::size_t(j - kMinPow)] = compute_g(j);
    return t;
}();

// vb/vbl/vbr: cp * 2^q * 10^-k rounded to an odd integer when it is not one. `h` aligns g * cp / 2^64 to 32 fraction bits.
inline std::uint32_t round_odd(std::uint64_t g, std::uint64_t cp) {
    const std::uint64_t x1 = std::uint64_t(u128(g) * cp >> 64);  // value * 2^32
    return std::uint32_t(x1 >> 32) | std::uint32_t((x1 & 0xFFFFFFFFu) != 0);
}

struct Decimal {
    std::uint32_t digits;  // the shortest digit string, possibly with trailing zeros
    int exp10;             // value = digits * 10^exp10
};

Decimal shortest(std::uint32_t c, int q, bool regular) {
    const std::uint32_t out = c & 1;
    const std::uint64_t cb = std::uint64_t(c) << 2;
    const std::uint64_t cbr = cb + 2;
    std::uint64_t cbl;
    int k;
    if (regular) {
        cbl = cb - 2;
        k = flog10pow2(q);
    } else {
        cbl = cb - 1;
        k = flog10threeQuartersPow2(q);
    }
    const int h = q + flog2pow10(-k) + 1 + 32;
    const std::uint64_t g = kG[std::size_t(-k - kMinPow)];
    const std::uint32_t vb = round_odd(g, cb << h), vbl = round_odd(g, cbl << h), vbr = round_odd(g, cbr << h);
    const std::uint32_t s = vb >> 2;
    if (s >= 10) {
        const std::uint32_t sp10 = 10 * (s / 10), tp10 = sp10 + 10;
        const bool upin = vbl + out <= 4 * sp10, wpin = 4 * tp10 + out <= vbr;
        if (upin != wpin) return {(upin ? sp10 : tp10) / 10, k + 1};
    }
    const std::uint32_t t = s + 1;
    const bool uin = vbl + out <= 4 * s, win = 4 * t + out <= vbr;
    if (uin != win) return {uin ? s : t, k};
    const std::int64_t cmp = std::int64_t(vb) - 2 * std::int64_t(s + t);
    return {cmp < 0 || (cmp == 0 && (s & 1) == 0) ? s : t, k};
}

// The decimal text of d (1 <= d < 10^9) without its trailing zeros, at out (16 bytes): returns its length, and the
// number of zeros dropped in `zeros`. The 8 low digits are formed at once in a 64-bit word (one digit per byte, the
// first in the low byte) by multiply-shift divisions on lanes: 4 + 4 digits, pairs, digits; no loop.
int digit_text(std::uint32_t d, char* out, int& zeros) {
    static constexpr std::uint32_t kPow10[10] = {1, 10, 100, 1000, 10000, 100000, 1000000, 10000000, 100000000, 1000000000};
    const int bits = 32 - __builtin_clz(d);
    const int t = (bits * 1233) >> 12;  // floor(log10(2^bits))
    const int n = t + 1 - (d < kPow10[t]);
    const std::uint32_t lo = d % 100000000;
    std::uint64_t v = lo / 10000 | std::uint64_t(lo % 10000) << 32;
    std::uint64_t q = (v * 10486) >> 20 & 0x0000007F0000007Full;  // x / 100 for x < 10^4 in each 32-bit lane
    v = q | (v - q * 100) << 16;
    q = (v * 103) >> 10 & 0x000F000F000F000Full;  // x / 10 for x < 100 in each 16-bit lane
    v = (q | (v - q * 10) << 8) | 0x3030303030303030ull;
    const std::uint64_t z = v ^ 0x3030303030303030ull;  // nonzero bytes: digits other than 0
    zeros = z ? __builtin_clzll(z) >> 3 : 8;
    if (n == 9) {
        out[0] = char('0' + d / 100000000);
        std::memcpy(out + 1, &v, 8);
    } else {
        v >>= 8 * (8 - n);  // the n digits from the low byte
        std::memcpy(out, &v, 8);
    }
    return n - zeros;
}

char* format_float(char* d, float v) {
    std::uint32_t bits;
    std::memcpy(&bits, &v, 4);
    if (bits >> 31) *d++ = '-';
    const int E = int(bits >> 23 & 0xFF);
    const std::uint32_t frac = bits & 0x7FFFFF;
    if (E == 0xFF) return put_text(d, frac ? "nan" : "inf");
    if (E == 0 && frac == 0) return put_char(d, '0');
    std::uint32_t c = frac;
    int q = -149;
    if (E != 0) {
        c |= 0x800000;
        q = E - 150;
    }
    Decimal dec = shortest(c, q, frac != 0 || E <= 1);
    // The digits, left-aligned in a buffer of 16 so that every copy below has a fixed size of 8 or 16 bytes (the
    // caller's kFloatMax bytes cover what they write past the text); trailing zeros dropped into the exponent.
    char digits[16] = {};
    int zeros;
    const int n = digit_text(dec.digits, digits, zeros);
    dec.exp10 += zeros;
    const int x10 = dec.exp10 + n - 1;  // exponent of the first digit
    // Characters of each form: fixed "ddd00", "dd.ddd" or "0.000ddd"; scientific "d.ddde+XX" (float exponents < 100).
    const int fixed = x10 >= 0 ? (n <= x10 + 1 ? x10 + 1 : n + 1) : n + 1 - x10;
    const int scientific = n + (n > 1 ? 1 : 0) + 4;
    // An integer of 2^25 or more (q > 0) written in fixed form: its exact digits are no longer than the shortest
    // digits padded with zeros, and of texts of equal length to_chars takes the one closest to the value.
    if (q > 0 && x10 < scientific) {
        const std::uint64_t exact = std::uint64_t(c) << q;
        if (int(decimal_digits(exact)) <= scientific) return put_uint(d, exact);
    }
    if (fixed <= scientific) {
        if (x10 < 0) {  // "0." and at most 3 zeros (else scientific is shorter), then the digits
            std::memcpy(d, "0.000000", 8);
            d += 1 - x10;
            std::memcpy(d, digits, 16);
            return d + n;
        }
        const int int_digits = x10 + 1;
        if (n <= int_digits) {  // the digits and at most 5 zeros
            std::memcpy(d, digits, 16);
            std::memcpy(d + n, "00000000", 8);
            return d + int_digits;
        }
        std::memcpy(d, digits, 8);  // int_digits < n <= 9
        d[int_digits] = '.';
        std::memcpy(d + int_digits + 1, digits + int_digits, 8);
        return d + n + 1;
    }
    d[0] = digits[0];
    d[1] = '.';
    std::memcpy(d + 2, digits + 1, 8);
    d += n > 1 ? n + 1 : 1;
    const int ax = x10 < 0 ? -x10 : x10;
    d[0] = 'e';
    d[1] = x10 < 0 ? '-' : '+';
    d[2] = char('0' + ax / 10);
    d[3] = char('0' + ax % 10);
    return d + 4;
}

// Texts of recently written floats by bits, per thread (direct-mapped): meshes repeat values (a flat face's normal at
// each corner, coordinates shared by neighbouring triangles, axis values), and a repeat is a 16-byte copy.
struct Memo {
    static constexpr unsigned kBits = 6;
    std::uint32_t bits[1 << kBits];
    std::uint8_t len[1 << kBits];
    char text[1 << kBits][16];
    constexpr Memo() : bits{}, len{}, text{} {
        for (auto& t : text) t[0] = '0';  // every entry starts as +0, whose text is "0"
        for (auto& n : len) n = 1;
    }
};
constinit thread_local Memo memo;

}  // namespace

char* put_float(char* d, float v) {
    std::uint32_t bits;
    std::memcpy(&bits, &v, 4);
    const std::uint32_t slot = (bits * 0x9E3779B1u) >> (32 - Memo::kBits);
    if (memo.bits[slot] == bits) {
        std::memcpy(d, memo.text[slot], 16);
        return d + memo.len[slot];
    }
    char* const end = format_float(d, v);
    memo.bits[slot] = bits;
    memo.len[slot] = std::uint8_t(end - d);
    std::memcpy(memo.text[slot], d, 16);
    return end;
}

}  // namespace cadcore::enc
