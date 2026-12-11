// Allocation-free cursor for line-oriented ASCII formats (STL, OBJ, PLY, OFF, DXF, STEP).
#pragma once

#include <cstdint>
#include <string_view>
#include <system_error>

#include "cadcore/error.hpp"
#include <charconv>
#include <cstring>
#include <limits>
#include <type_traits>
#include <functional>
#include <vector>

namespace cadcore::text {

inline constexpr double kPow10[23] = {1e0,  1e1,  1e2,  1e3,  1e4,  1e5,  1e6,  1e7,  1e8,  1e9,  1e10, 1e11,
                                      1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22};

// The value m * 10^exp10 (negated when neg) when Clinger's fast path converts it exactly: m below 2^53 and a power of
// ten whose magnitude is at most 22 make one correctly rounded multiply or divide. A float goes through that double;
// double rounding can only differ from direct rounding when the double is exactly halfway between two floats, which is
// refused like everything outside the fast path (false: std::from_chars decides). Zero digits are a signed zero at
// any exponent.
template <class T> bool clinger(std::uint64_t m, int exp10, bool neg, T& out) {
    if (m == 0) {
        out = neg ? -T(0) : T(0);
        return true;
    }
    if (m > (std::uint64_t(1) << 53) || exp10 < -22 || exp10 > 22) return false;
    double v = double(m);
    v = exp10 < 0 ? v / kPow10[-exp10] : v * kPow10[exp10];
    if (neg) v = -v;
    if constexpr (sizeof(T) == sizeof(float)) {
        std::uint64_t bits;
        std::memcpy(&bits, &v, 8);
        const int be = int(bits >> 52 & 0x7ff);
        const bool midpoint = (bits & 0x1fffffff) == 0x10000000;
        if (midpoint || be <= 1023 - 126 || be >= 1023 + 127) return false;
    }
    out = T(v);
    return true;
}

// A float from all digits m (above 2^53, so not exact as a double) and a power of ten whose magnitude is at most 22.
// double(m) and the multiply or divide round once each: the double v is within 2^-52 |x| of the exact x, under 3 of its
// ulps. Rounding v to a float gives the float nearest to x unless a midpoint between two floats lies between them;
// a midpoint has the 29 bits below float precision at 0x10000000, so v farther than 4 ulps from that pattern rounds
// like x. Anything nearer, outside the normal float range or the power range is refused (false: std::from_chars).
inline bool float_from_wide(std::uint64_t m, int exp10, bool neg, float& out) {
    if (exp10 < -22 || exp10 > 22) return false;
    double v = double(m);
    v = exp10 < 0 ? v / kPow10[-exp10] : v * kPow10[exp10];
    std::uint64_t bits;
    std::memcpy(&bits, &v, 8);
    const int be = int(bits >> 52 & 0x7ff);
    const std::int64_t from_midpoint = std::int64_t(bits & 0x1fffffff) - 0x10000000;
    if (from_midpoint >= -4 && from_midpoint <= 4) return false;
    if (be <= 1023 - 126 || be >= 1023 + 127) return false;
    out = float(neg ? -v : v);
    return true;
}

// The exponent part at p ("e" or "E", optional sign, digits; without digits there is none): added to exp10 (its
// magnitude capped at 100000), returns its end.
inline const char* exponent_part(const char* p, const char* e, int& exp10) {
    if (p < e && (*p == 'e' || *p == 'E')) {
        const char* q = p + 1;
        const bool eneg = q < e && *q == '-';
        if (q < e && (*q == '-' || *q == '+')) ++q;
        if (q < e && unsigned(*q - '0') < 10) {
            int x = 0;
            while (q < e && unsigned(*q - '0') < 10) { if (x < 100000) x = x * 10 + (*q - '0'); ++q; }
            exp10 += eneg ? -x : x;
            return q;
        }
    }
    return p;
}

// parse_real for any input: the first 19 significant digits form the mantissa (later ones only scale it), then
// clinger or std::from_chars.
template <class T> const char* parse_real_general(const char* b, const char* e, T& out) {
    const char* p = b;
    const bool neg = p < e && *p == '-';
    if (neg) ++p;
    std::uint64_t m = 0;
    int digits = 0, exp10 = 0;
    const char* d0 = p;
    while (p < e && unsigned(*p - '0') < 10) { if (digits < 19) { m = m * 10 + unsigned(*p - '0'); if (m) ++digits; } else ++exp10; ++p; }
    const bool int_part = p != d0;
    bool frac_part = false;
    if (p < e && *p == '.') {
        ++p;
        const char* f0 = p;
        while (p < e && unsigned(*p - '0') < 10) { if (digits < 19) { m = m * 10 + unsigned(*p - '0'); if (m) ++digits; --exp10; } ++p; }
        frac_part = p != f0;
    }
    if (!int_part && !frac_part) {  // inf, nan, or not a number
        const auto r = std::from_chars(b, e, out, std::chars_format::general);
        return r.ec == std::errc() ? r.ptr : nullptr;
    }
    p = exponent_part(p, e, exp10);
    if (clinger(m, exp10, neg, out)) return p;
    const auto r = std::from_chars(b, e, out, std::chars_format::general);
    return r.ec == std::errc() ? r.ptr : nullptr;
}

// Decimal number at [b, e): sets out, returns the end of the number or nullptr. Results are identical to std::from_chars.
// The common form, at most 19 digits ([-]digits[.digits][e[+-]digits]), is read in one pass without counting
// significant digits (with at most 19 digits all of them are); anything else is parse_real_general's.
template <class T> const char* parse_real(const char* b, const char* e, T& out) {
    const char* p = b;
    const bool neg = p < e && *p == '-';
    p += neg;
    const char* const d0 = p;
    std::uint64_t m = 0;
    while (p < e && unsigned(*p - '0') < 10) m = m * 10 + unsigned(*p++ - '0');
    std::size_t digits = std::size_t(p - d0);
    int exp10 = 0;
    if (p < e && *p == '.') {
        const char* const f0 = ++p;
        while (p < e && unsigned(*p - '0') < 10) m = m * 10 + unsigned(*p++ - '0');
        exp10 = -int(p - f0);
        digits += std::size_t(p - f0);
    }
    if (digits - 1 >= 19) {  // no digit or more than 19
        // Without a digit only "inf", "infinity" and "nan" (any case) are numbers to std::from_chars
        if (digits == 0 && (p >= e || (*p != 'i' && *p != 'I' && *p != 'n' && *p != 'N'))) return nullptr;
        return parse_real_general(b, e, out);
    }
    p = exponent_part(p, e, exp10);
    if constexpr (std::is_same_v<T, float>) {
        // Digits and power of ten exact as floats (below 2^24, 10^10 = 2^10 * 5^10 < 2^34): one correctly rounded
        // float multiply or divide (cheaper than the double path; most text floats have at most 7 digits).
        static constexpr float kPow10f[11] = {1e0f, 1e1f, 1e2f, 1e3f, 1e4f, 1e5f, 1e6f, 1e7f, 1e8f, 1e9f, 1e10f};
        if (m < (1u << 24) && exp10 >= -10 && exp10 <= 10) {
            const float v = exp10 < 0 ? float(m) / kPow10f[-exp10] : float(m) * kPow10f[exp10];
            out = neg ? -v : v;
            return p;
        }
    }
    if (clinger(m, exp10, neg, out)) return p;
    if constexpr (std::is_same_v<T, float>)  // every digit is in m here
        if (m > (std::uint64_t(1) << 53) && float_from_wide(m, exp10, neg, out)) return p;
    const auto r = std::from_chars(b, e, out, std::chars_format::general);
    return r.ec == std::errc() ? r.ptr : nullptr;
}

// Integer at [b, e) ('-' allowed, no '+'): sets out, returns the end or nullptr; the result of std::from_chars. Up to 18 digits
// that fit T are summed directly (from_chars costs several times as much on the short indices of OBJ, 3MF and DXF);
// anything else (more digits, out of range, a sign on an unsigned type) is std::from_chars' to decide; no digit is no integer.
template <class T> const char* parse_integer(const char* b, const char* e, T& out) {
    const char* p = b;
    const bool neg = p < e && *p == '-';
    p += neg;
    const char* const d0 = p;
    unsigned long long v = 0;  // wraps after 19 digits, which then go to from_chars
    while (p < e && unsigned(*p - '0') < 10) v = v * 10 + unsigned(*p++ - '0');
    constexpr unsigned long long hi = static_cast<unsigned long long>(std::numeric_limits<T>::max());
    if (std::size_t(p - d0) - 1 < 18 && (neg ? std::is_signed_v<T> && v <= hi + 1 : v <= hi)) {
        out = neg ? static_cast<T>(0 - v) : static_cast<T>(v);
        return p;
    }
    if (p == d0) return nullptr;
    const auto r = std::from_chars(b, e, out);
    return r.ec == std::errc() ? r.ptr : nullptr;
}

inline bool is_space(char c) { return c == ' ' || c == '\t' || c == '\r' || c == '\f' || c == '\v'; }

class Cursor {
public:
    explicit Cursor(std::string_view s, std::size_t base_offset = 0) : s_(s), p_(0), base_(base_offset) {}

    // When enabled, '#' starts a comment that runs to the end of the line (OBJ, OFF, commented STL).
    void set_hash_comments(bool on) { hash_ = on; }

    bool eof() const { return p_ >= s_.size(); }
    std::size_t offset() const { return base_ + p_; }
    char peek() const { return eof() ? '\0' : s_[p_]; }

    void skip_spaces() { while (p_ < s_.size() && is_space(s_[p_])) ++p_; }
    void skip_ws_and_newlines() {
        while (p_ < s_.size()) {
            if (is_space(s_[p_]) || s_[p_] == '\n') ++p_;
            else if (hash_ && s_[p_] == '#') next_line();
            else break;
        }
    }
    bool at_eol() { skip_spaces(); return eof() || s_[p_] == '\n' || (hash_ && s_[p_] == '#'); }
    void next_line() {
        while (p_ < s_.size() && s_[p_] != '\n') ++p_;
        if (p_ < s_.size()) ++p_;
    }
    // Rest of the current line (without the newline, trailing spaces trimmed); advances past it.
    std::string_view rest_of_line() {
        skip_spaces();
        std::size_t start = p_;
        while (p_ < s_.size() && s_[p_] != '\n' && !(hash_ && s_[p_] == '#')) ++p_;
        std::size_t end = p_;
        while (end > start && is_space(s_[end - 1])) --end;
        next_line();
        return s_.substr(start, end - start);
    }
    // Next whitespace-delimited token on the current line; empty at end of line.
    std::string_view token() {
        skip_spaces();
        std::size_t start = p_;
        if (hash_ && p_ < s_.size() && s_[p_] == '#') return s_.substr(start, 0);
        while (p_ < s_.size() && !is_space(s_[p_]) && s_[p_] != '\n' && !(hash_ && s_[p_] == '#')) ++p_;
        return s_.substr(start, p_ - start);
    }
    // The next token on the current line, without consuming it.
    std::string_view token_peek() {
        std::size_t save = p_;
        std::string_view t = token();
        p_ = save;
        return t;
    }
    // Next token across line breaks.
    std::string_view token_any() {
        skip_ws_and_newlines();
        return token();
    }

    template <class T> bool try_number(T& out) {
        skip_spaces();
        const char* b = s_.data() + p_;
        const char* e = s_.data() + s_.size();
        if (b < e && *b == '+') ++b;
        const char* end;
        if constexpr (std::is_floating_point_v<T>) end = parse_real(b, e, out);
        else end = parse_integer(b, e, out);
        if (!end) return false;
        p_ = static_cast<std::size_t>(end - s_.data());
        return true;
    }
    template <class T> T number(const char* what) {
        T v{};
        if (!try_number(v)) fail(ErrorCode::Malformed, std::string("expected number for ") + what, offset());
        return v;
    }
    bool try_int(long long& out) {
        skip_spaces();
        const char* b = s_.data() + p_;
        const char* e = s_.data() + s_.size();
        if (b < e && *b == '+') ++b;
        const char* const end = parse_integer(b, e, out);
        if (!end) return false;
        p_ = static_cast<std::size_t>(end - s_.data());
        return true;
    }
    long long integer(const char* what) {
        long long v = 0;
        if (!try_int(v)) fail(ErrorCode::Malformed, std::string("expected integer for ") + what, offset());
        return v;
    }
    long long integer_any(const char* what) {
        skip_ws_and_newlines();
        return integer(what);
    }
    bool consume(char c) {
        if (peek() == c) { ++p_; return true; }
        return false;
    }
    std::size_t position() const { return p_; }
    std::string_view text() const { return s_; }
    void set_position(std::size_t p) { p_ = p; }

private:
    std::string_view s_;
    std::size_t p_;
    std::size_t base_;
    bool hash_ = false;
};

// Cursor with the rules of Cursor and '#' comments, on raw pointers (the hot loops of the OBJ and ASCII STL decoders).
struct Scan {
    const char* p;
    const char* e;
    const char* base;  // start of the text, for offsets
    std::size_t offset() const { return std::size_t(p - base); }
    void spaces() { while (p < e && is_space(*p)) ++p; }
    bool eol() { spaces(); return p >= e || *p == '\n' || *p == '#'; }
    void next_line() {
        if (p < e && *p == '\n') {  // usually there already
            ++p;
            return;
        }
        const void* nl = std::memchr(p, '\n', std::size_t(e - p));
        p = nl ? static_cast<const char*>(nl) + 1 : e;
    }
    // Spaces, newlines and comments.
    void blank() {
        while (p < e) {
            if (is_space(*p) || *p == '\n') ++p;
            else if (*p == '#') next_line();
            else break;
        }
    }
    template <class T> bool number(T& out) {
        spaces();
        const char* b = p;
        if (b < e && *b == '+') ++b;
        const char* end;
        if constexpr (std::is_floating_point_v<T>) end = parse_real(b, e, out);
        else end = parse_integer(b, e, out);
        if (!end) return false;
        p = end;
        return true;
    }
    template <class T> T need(const char* what) {
        T v{};
        if (!number(v)) fail(ErrorCode::Malformed, std::string(std::is_floating_point_v<T> ? "expected number for " : "expected integer for ") + what, offset());
        return v;
    }
    std::string_view token_any() { blank(); return token(); }
    // The next token on the line is `k` (compared in place): consumed; else only spaces are. keyword_any: across lines.
    bool keyword_any(std::string_view k) { blank(); return keyword(k); }
    bool keyword(std::string_view k) {
        spaces();
        if (std::size_t(e - p) < k.size() || std::memcmp(p, k.data(), k.size()) != 0) return false;
        const char* q = p + k.size();
        if (q < e && !is_space(*q) && *q != '\n' && *q != '#') return false;
        p = q;
        return true;
    }
    std::string_view token() {
        spaces();
        const char* b = p;
        while (p < e && !is_space(*p) && *p != '\n' && *p != '#') ++p;
        return {b, std::size_t(p - b)};
    }
    // The rest of the line before a comment, trailing blanks trimmed; moves to the next line.
    std::string_view rest_of_line() {
        spaces();
        const char* b = p;
        while (p < e && *p != '\n' && *p != '#') ++p;
        const char* end = p;
        while (end > b && is_space(end[-1])) --end;
        next_line();
        return {b, std::size_t(end - b)};
    }
};

// Text of a buffer as UTF-8: strips a UTF-8 BOM, transcodes UTF-16 LE/BE (with BOM).
// `storage` holds the transcoded text when a copy is needed.
std::string_view as_utf8(std::string_view raw, std::string& storage);

// The lines of t[from, end): the newlines of every 64 KB block, counted on up to `threads` threads, from which the
// start of any line is found by scanning at most one block. A line starts at `from` and after every '\n' before the end.
class LineIndex {
public:
    LineIndex() = default;
    LineIndex(std::string_view t, std::size_t from, unsigned threads);
    bool empty() const { return t_.data() == nullptr; }
    // pos is the start of a line.
    bool line_start(std::size_t pos) const;
    // Lines from the line at pos (a line start) to the end, that one included.
    std::size_t lines_from(std::size_t pos) const;
    // Start of the line r lines after the line at pos (r = 0: pos); the end of t when there are fewer.
    std::size_t line_after(std::size_t pos, std::size_t r) const;

private:
    static constexpr std::size_t kBlock = std::size_t(1) << 16;
    std::string_view t_;
    std::size_t from_ = 0;
    std::vector<std::uint32_t> counts_;  // newlines per block
};

// Parallel parse of `count` records written one per line, the first at line start `pos` of the text of `lines`.
// Part k gets records [first, first + n) starting at its line, and parse(k, line_offset, first, n) returns the offset
// after its last record. Returns the offset after record count - 1, or npos when the layout is not one record per
// line (a part ends elsewhere than the next part's line, or throws): the caller then parses sequentially.
// Requires count >= 2 * threads; parts = 1 returns npos at once.
std::size_t parallel_line_records(const LineIndex& lines, std::size_t pos, std::size_t count, unsigned threads, std::size_t& parts,
                                  const std::function<std::size_t(std::size_t, std::size_t, std::size_t, std::size_t)>& parse);

inline std::string_view trim(std::string_view s) {
    auto ws = [](char c) { return c == ' ' || c == '\t' || c == '\r' || c == '\n'; };
    while (!s.empty() && ws(s.front())) s.remove_prefix(1);
    while (!s.empty() && ws(s.back())) s.remove_suffix(1);
    return s;
}

inline bool iequals_prefix(std::string_view s, std::string_view prefix) {
    if (s.size() < prefix.size()) return false;
    for (std::size_t i = 0; i < prefix.size(); ++i) {
        char a = s[i], b = prefix[i];
        if (a >= 'A' && a <= 'Z') a = char(a - 'A' + 'a');
        if (b >= 'A' && b <= 'Z') b = char(b - 'A' + 'a');
        if (a != b) return false;
    }
    return true;
}

}  // namespace cadcore::text
