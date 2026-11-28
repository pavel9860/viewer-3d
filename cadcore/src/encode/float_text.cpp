// Shortest round-trip decimal text of a float32 (Schubfach, R. Giulietti, "The Schubfach way to render
// doubles", 2020), written from the paper's construction.
//
// A float is v = c * 2^q (c < 2^24). Its rounding interval (the reals that read back as v) is
// [v - 2^(q-1), v + 2^(q-1)] with the ends inside only when c is even (round to nearest even); below a power
// of two the lower half is a quarter wide. Scaled by 4 * 10^-k, with k = floor(log10(2^q)) so the interval is
// 1 to 10 units of 10^k wide, the ends are vbl and vbr and v is vb. They are computed as integers rounded to
// odd from the exact rational with a 64-bit approximation g of 10^-k (rounded up, normalised), which the paper
// proves enough for 24-bit significands. The shortest decimal in the interval is then: one digit shorter if a
// multiple of 10 lies inside (and only one does), else the integer s or s+1 (the one inside, or the closer, ties
// to even). The result is the same digit string as std::to_chars gives; tests compare all of them.
//
// Layout: plain decimal for decimal exponents -5..8 ("0.0001234", "123456789"), else d.ddde+XX.
#include <array>
#include <cstring>

#include "encode/common.hpp"

namespace cadcore::enc {
namespace {

// floor(q * log10(2)), floor(q * log10(3/4 * 2^q)... ) and floor(e * log2(10)) by fixed-point multiplication;
// exact for the ranges used here (checked against long double in the tests).
constexpr int flog10pow2(int q) { return int((std::int64_t(q) * 661971961083LL) >> 41); }
constexpr int flog10threeQuartersPow2(int q) { return int((std::int64_t(q) * 661971961083LL - 274743187321LL) >> 41); }
constexpr int flog2pow10(int e) { return int((std::int64_t(e) * 913124641741LL) >> 38); }

__extension__ typedef unsigned __int128 u128;

constexpr int kMinPow = -31, kMaxPow = 45;  // 10^j for j = -k over the float exponent range

// 256-bit unsigned integer, little-endian 32-bit limbs: just enough for floor(2^n / 5^j).
struct Big {
    std::array<std::uint32_t, 8> w{};
    void set_bit(int n) { w[std::size_t(n / 32)] |= 1u << (n % 32); }
    void div_small(std::uint32_t d) {
        std::uint64_t rem = 0;
        for (int i = 7; i >= 0; --i) {
            const std::uint64_t cur = rem << 32 | w[std::size_t(i)];
            w[std::size_t(i)] = std::uint32_t(cur / d);
            rem = cur % d;
        }
    }
    std::uint64_t low64() const { return std::uint64_t(w[1]) << 32 | w[0]; }
};

// g(j) = floor(10^j * 2^-m) + 1 with m = flog2pow10(j) - 63, so that 2^63 <= g < 2^64 + 1.
std::uint64_t compute_g(int j) {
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

const std::array<std::uint64_t, kMaxPow - kMinPow + 1>& g_table() {
    static const auto table = [] {
        std::array<std::uint64_t, kMaxPow - kMinPow + 1> t{};
        for (int j = kMinPow; j <= kMaxPow; ++j) t[std::size_t(j - kMinPow)] = compute_g(j);
        return t;
    }();
    return table;
}

// vb/vbl/vbr: cp * 2^q * 10^-k rounded to an odd integer when it is not one. `h` aligns g * cp / 2^64 to 32 fraction bits.
inline std::uint32_t round_odd(std::uint64_t g, std::uint64_t cp) {
    const std::uint64_t x1 = std::uint64_t(u128(g) * cp >> 64);  // value * 2^32
    return std::uint32_t(x1 >> 32) | std::uint32_t((x1 & 0xFFFFFFFFu) != 0);
}

struct Decimal {
    std::uint32_t digits;  // the shortest digit string, possibly with trailing zeros (put_float trims them)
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
    const std::uint64_t g = g_table()[std::size_t(-k - kMinPow)];
    const std::uint32_t vb = round_odd(g, cb << h), vbl = round_odd(g, cbl << h), vbr = round_odd(g, cbr << h);
    const std::uint32_t s = vb >> 2;
    std::uint32_t d;
    int e = k;
    if (s >= 10) {
        const std::uint32_t sp10 = 10 * (s / 10), tp10 = sp10 + 10;
        const bool upin = vbl + out <= 4 * sp10, wpin = 4 * tp10 + out <= vbr;
        if (upin != wpin) {
            d = (upin ? sp10 : tp10) / 10;
            e = k + 1;
            return {d, e};
        }
    }
    {
        const std::uint32_t t = s + 1;
        const bool uin = vbl + out <= 4 * s, win = 4 * t + out <= vbr;
        if (uin != win) {
            d = uin ? s : t;
        } else {
            const std::int64_t cmp = std::int64_t(vb) - 2 * std::int64_t(s + t);
            d = cmp < 0 || (cmp == 0 && (s & 1) == 0) ? s : t;
        }
    }
    return {d, e};
}

}  // namespace

char* put_float(char* d, float v) {
    std::uint32_t bits;
    std::memcpy(&bits, &v, 4);
    if (bits >> 31) d = put_char(d, '-');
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
    const Decimal dec = shortest(c, q, frac != 0 || E <= 1);
    char digits[12];
    int n = int(put_uint(digits, dec.digits) - digits);
    int e10 = dec.exp10;
    while (n > 1 && digits[n - 1] == '0') { --n; ++e10; }
    const int x10 = e10 + n - 1;  // exponent of the first digit
    if (x10 >= -5 && x10 <= 8) {
        if (x10 < 0) {
            d = put_text(d, "0.");
            for (int i = -1; i > x10; --i) *d++ = '0';
            std::memcpy(d, digits, std::size_t(n));
            return d + n;
        }
        const int int_digits = x10 + 1;
        if (n <= int_digits) {
            std::memcpy(d, digits, std::size_t(n));
            d += n;
            for (int i = n; i < int_digits; ++i) *d++ = '0';
            return d;
        }
        std::memcpy(d, digits, std::size_t(int_digits));
        d += int_digits;
        *d++ = '.';
        std::memcpy(d, digits + int_digits, std::size_t(n - int_digits));
        return d + (n - int_digits);
    }
    *d++ = digits[0];
    if (n > 1) {
        *d++ = '.';
        std::memcpy(d, digits + 1, std::size_t(n - 1));
        d += n - 1;
    }
    *d++ = 'e';
    *d++ = x10 < 0 ? '-' : '+';
    const int ax = x10 < 0 ? -x10 : x10;
    if (ax >= 10) *d++ = char('0' + ax / 10);
    *d++ = char('0' + ax % 10);
    return d;
}

}  // namespace cadcore::enc
