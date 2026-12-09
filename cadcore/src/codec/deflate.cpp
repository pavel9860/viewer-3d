// DEFLATE encoder written from RFC 1951.
//
// Pipeline per segment (see deflate.hpp): LZ77 over a hash chain of 3-byte prefixes (greedy for levels 1-3, lazy matching
// above, the chain length and the "nice" match length growing with the level) produces tokens (a literal byte, or a
// length 3..258 with a distance 1..32768); every kBlockTokens tokens a block is written as the shortest of
//   stored   3 header bits, padding to the byte boundary, LEN, NLEN, the raw bytes (at most 65535 per stored block)
//   fixed    the code of 3.2.6
//   dynamic  header of 3.2.7 (HLIT, HDIST, HCLEN, the code length code, the run-length coded lengths) and the codes
// Codes are canonical (3.2.2) and written most significant bit first into the least-significant-bit-first stream (3.1.1).
// Lengths come from package-merge, which gives the optimal lengths under the limit of 15 bits (7 for the code length code).
// A code that would have fewer than two symbols is padded with unused ones, so every code written is complete (RFC 1951
// allows incomplete codes in these two cases only, and decoders differ in whether they accept them).
#include "codec/deflate.hpp"

#include <algorithm>
#include <array>
#include <cstring>

#include "codec/deflate_tables.hpp"
#include "core/parallel.hpp"

namespace cadcore::codec {
namespace {

using namespace deflate_tables;

constexpr int kMaxBits = 15, kCodeLengthBits = 7;
constexpr std::size_t kWindow = 32768;
constexpr std::size_t kMaxStored = 65535;
constexpr std::size_t kBlockTokens = std::size_t(1) << 15;
constexpr int kHashBits = 15;
constexpr int kLitLenSymbols = 286, kDistSymbols = 30, kCodeLengthSymbols = 19;
constexpr int kEndOfBlock = 256;

// --- tables ---------------------------------------------------------------------------------------

struct Tables {
    std::array<std::uint8_t, 259> length_code{};     // length 3..258 -> index into kLenBase
    std::array<std::uint8_t, 512> distance_code{};   // [d - 1] for d <= 256, [256 + ((d - 1) >> 7)] above
    Tables() {
        for (int c = 0; c < 29; ++c)
            for (int l = kLenBase[c]; l < (c + 1 < 29 ? kLenBase[c + 1] : 259); ++l) length_code[std::size_t(l)] = std::uint8_t(c);
        for (int c = 0; c < 30; ++c)
            for (int d = kDistBase[c]; d < (c + 1 < 30 ? kDistBase[c + 1] : 32769); ++d) {
                const std::size_t i = d <= 256 ? std::size_t(d - 1) : 256 + (std::size_t(d - 1) >> 7);
                distance_code[i] = std::uint8_t(c);
            }
    }
};
const Tables& tables() {
    static const Tables t;
    return t;
}

inline unsigned distance_code(unsigned d) {
    const Tables& t = tables();
    return d <= 256 ? t.distance_code[d - 1] : t.distance_code[256 + ((d - 1) >> 7)];
}

// --- Huffman codes --------------------------------------------------------------------------------

// Optimal code lengths not above `limit` for the symbols with a non-zero frequency (package-merge: each of the `limit`
// levels is the merge of the leaves with the pairs of the level below; the 2m - 2 cheapest items of the top level are
// taken, and a symbol's length is the number of selected levels that contain it). Ties go to the lower symbol, so the lengths
// are a function of the frequencies. At least two symbols must have a frequency.
}  // namespace

void huffman_code_lengths(const std::uint32_t* freq, int n, int limit, std::uint8_t* len) {
    std::fill(len, len + n, std::uint8_t(0));
    std::vector<int> syms;
    for (int i = 0; i < n; ++i)
        if (freq[i]) syms.push_back(i);
    std::stable_sort(syms.begin(), syms.end(), [&](int a, int b) { return freq[a] < freq[b]; });
    const std::size_t m = syms.size();
    if (m == 0) return;
    if (m == 1) { len[syms[0]] = 1; return; }
    struct Item { std::uint64_t weight; int leaf; };   // leaf: rank among syms, or -1 for a package of two items of the level below
    std::vector<std::vector<Item>> level(std::size_t(limit) + 2);
    for (int l = limit; l >= 1; --l) {
        const std::vector<Item>& below = level[std::size_t(l) + 1];
        std::vector<Item> packages;
        for (std::size_t k = 0; k + 1 < below.size(); k += 2) packages.push_back({below[k].weight + below[k + 1].weight, -1});
        std::vector<Item>& cur = level[std::size_t(l)];
        cur.reserve(m + packages.size());
        std::size_t a = 0, b = 0;
        while (a < m || b < packages.size()) {
            if (b == packages.size() || (a < m && freq[syms[a]] <= packages[b].weight)) { cur.push_back({freq[syms[a]], int(a)}); ++a; }
            else cur.push_back(packages[b++]);
        }
    }
    std::vector<char> selected(2 * m - 2, 1);   // items of the current level that are in the solution
    for (int l = 1; l <= limit; ++l) {
        const std::vector<Item>& cur = level[std::size_t(l)];
        std::vector<char> next(level[std::size_t(l) + 1].size(), 0);
        std::size_t package = 0;
        for (std::size_t i = 0; i < cur.size(); ++i) {
            const bool take = i < selected.size() && selected[i];
            if (cur[i].leaf >= 0) {
                if (take) ++len[syms[std::size_t(cur[i].leaf)]];
            } else {
                if (take) next[2 * package] = next[2 * package + 1] = 1;
                ++package;
            }
        }
        selected = std::move(next);
    }
}

namespace {

void code_lengths(const std::uint32_t* freq, int n, int limit, std::uint8_t* len) { huffman_code_lengths(freq, n, limit, len); }

std::uint16_t reversed(std::uint32_t code, int bits) {
    std::uint32_t r = 0;
    for (int i = 0; i < bits; ++i) r |= ((code >> i) & 1u) << (bits - 1 - i);
    return std::uint16_t(r);
}

// Canonical codes (3.2.2) of the lengths, bit-reversed for the LSB-first stream.
void canonical_codes(const std::uint8_t* len, int n, std::uint16_t* code) {
    std::array<std::uint32_t, kMaxBits + 2> count{}, next{};
    for (int i = 0; i < n; ++i) ++count[len[i]];
    count[0] = 0;
    std::uint32_t c = 0;
    for (int b = 1; b <= kMaxBits; ++b) next[std::size_t(b)] = c = (c + count[std::size_t(b) - 1]) << 1;
    for (int i = 0; i < n; ++i) code[i] = len[i] ? reversed(next[len[i]]++, len[i]) : 0;
}

// Makes sure at least two symbols are used (a complete code needs two), by counting the lowest unused ones once.
void pad_symbols(std::uint32_t* freq, int n) {
    int used = 0;
    for (int i = 0; i < n; ++i) used += freq[i] != 0;
    for (int i = 0; used < 2 && i < n; ++i)
        if (!freq[i]) { freq[i] = 1; ++used; }
}

struct Code {
    std::uint8_t len[kLitLenSymbols]{};
    std::uint16_t bits[kLitLenSymbols]{};
};

// --- bit output -----------------------------------------------------------------------------------

class BitWriter {
public:
    explicit BitWriter(std::size_t reserve) : out_(reserve + 64) {}
    void put(std::uint32_t value, int n) {   // n <= 32; the low n bits of value
        acc_ |= std::uint64_t(value) << cnt_;
        cnt_ += n;
        if (cnt_ >= 32) {
            if (n_ + 8 > out_.size()) out_.resize(out_.size() * 2);
            const std::uint32_t w = std::uint32_t(acc_);
            std::memcpy(out_.data() + n_, &w, 4);   // little-endian hosts (the decoders assume it too)
            n_ += 4;
            acc_ >>= 32;
            cnt_ -= 32;
        }
    }
    void align() {   // zero bits up to the next byte boundary
        while (cnt_ > 0) {
            if (n_ + 8 > out_.size()) out_.resize(out_.size() * 2);
            out_[n_++] = std::uint8_t(acc_);
            acc_ >>= 8;
            cnt_ -= 8;
        }
        cnt_ = 0;
        acc_ = 0;
    }
    void bytes(const std::uint8_t* p, std::size_t n) {   // byte-aligned only
        if (n_ + n + 8 > out_.size()) out_.resize(std::max(out_.size() * 2, n_ + n + 8));
        std::memcpy(out_.data() + n_, p, n);
        n_ += n;
    }
    // One stored block per 65535 bytes (3.2.4); the last is the final one when `final`. An empty input is one empty block.
    void stored(const std::uint8_t* p, std::size_t n, bool final) {
        std::size_t done = 0;
        do {
            const std::size_t take = std::min(kMaxStored, n - done);
            put(final && done + take == n ? 1u : 0u, 1);
            put(0, 2);
            align();
            const std::uint16_t len = std::uint16_t(take), nlen = std::uint16_t(~take);
            std::uint8_t h[4];
            std::memcpy(h, &len, 2);
            std::memcpy(h + 2, &nlen, 2);
            bytes(h, 4);
            bytes(p + done, take);
            done += take;
        } while (done < n);
    }
    std::vector<std::uint8_t> finish() {
        align();
        out_.resize(n_);
        return std::move(out_);
    }

private:
    std::vector<std::uint8_t> out_;
    std::size_t n_ = 0;
    std::uint64_t acc_ = 0;
    int cnt_ = 0;
};

// --- blocks ---------------------------------------------------------------------------------------

struct Token {
    std::uint16_t value;   // the literal byte, or the length
    std::uint16_t dist;    // 0 for a literal
};

struct FixedCodes {
    std::uint8_t lit_len[288];
    std::uint16_t lit_bits[288];
    std::uint8_t dist_len[30];
    std::uint16_t dist_bits[30];
    FixedCodes() {
        for (int i = 0; i < 288; ++i) lit_len[i] = i < 144 ? 8 : i < 256 ? 9 : i < 280 ? 7 : 8;
        canonical_codes(lit_len, 288, lit_bits);
        for (int i = 0; i < 30; ++i) dist_len[i] = 5;
        canonical_codes(dist_len, 30, dist_bits);
    }
};
const FixedCodes& fixed_codes() {
    static const FixedCodes f;
    return f;
}

// The run-length coded code lengths of a dynamic block header: symbols 0..15 are lengths, 16 repeats the previous length
// 3..6 times, 17 is 3..10 zeros, 18 is 11..138 zeros (3.2.7). Runs do not cross from one alphabet to the other.
struct LengthSymbol {
    std::uint8_t symbol, extra_value, extra_bits;
};
void run_length_code(const std::uint8_t* lens, int n, std::vector<LengthSymbol>& out) {
    for (int i = 0; i < n;) {
        const std::uint8_t v = lens[i];
        int run = 1;
        while (i + run < n && lens[i + run] == v) ++run;
        i += run;
        if (v == 0) {
            while (run >= 3) {
                const int take = std::min(run, run >= 11 ? 138 : 10);
                if (take >= 11) out.push_back({18, std::uint8_t(take - 11), 7});
                else out.push_back({17, std::uint8_t(take - 3), 3});
                run -= take;
            }
            for (; run > 0; --run) out.push_back({0, 0, 0});
        } else {
            out.push_back({v, 0, 0});
            --run;
            while (run >= 3) {
                const int take = std::min(run, 6);
                out.push_back({16, std::uint8_t(take - 3), 2});
                run -= take;
            }
            for (; run > 0; --run) out.push_back({v, 0, 0});
        }
    }
}

// One block: the tokens of the input bytes [raw, raw + raw_size) and their frequencies. Chooses the block type and writes it.
class BlockWriter {
public:
    BlockWriter(BitWriter& out, BlockKind kind) : out_(out), kind_(kind) {}

    void write(const Token* tokens, std::size_t count, std::uint32_t* lit_freq, std::uint32_t* dist_freq, const std::uint8_t* raw, std::size_t raw_size, bool final) {
        lit_freq[kEndOfBlock] = 1;
        const FixedCodes& fx = fixed_codes();

        // fixed
        std::uint64_t fixed_bits = 3, extra_bits = 0;
        for (int s = 0; s < kLitLenSymbols; ++s) fixed_bits += std::uint64_t(lit_freq[s]) * fx.lit_len[s];
        for (int s = 0; s < kDistSymbols; ++s) fixed_bits += std::uint64_t(dist_freq[s]) * fx.dist_len[s];
        for (int c = 0; c < 29; ++c) extra_bits += std::uint64_t(lit_freq[257 + c]) * kLenExtra[c];
        for (int c = 0; c < kDistSymbols; ++c) extra_bits += std::uint64_t(dist_freq[c]) * kDistExtra[c];
        fixed_bits += extra_bits;

        // dynamic
        std::uint32_t lf[kLitLenSymbols], df[kDistSymbols];
        std::copy(lit_freq, lit_freq + kLitLenSymbols, lf);
        std::copy(dist_freq, dist_freq + kDistSymbols, df);
        pad_symbols(lf, kLitLenSymbols);
        pad_symbols(df, kDistSymbols);
        Code lit, dist;
        code_lengths(lf, kLitLenSymbols, kMaxBits, lit.len);
        code_lengths(df, kDistSymbols, kMaxBits, dist.len);
        canonical_codes(lit.len, kLitLenSymbols, lit.bits);
        canonical_codes(dist.len, kDistSymbols, dist.bits);
        int hlit = kLitLenSymbols, hdist = kDistSymbols;
        while (hlit > 257 && lit.len[hlit - 1] == 0) --hlit;
        while (hdist > 1 && dist.len[hdist - 1] == 0) --hdist;
        std::vector<LengthSymbol> symbols;
        run_length_code(lit.len, hlit, symbols);
        run_length_code(dist.len, hdist, symbols);
        std::uint32_t cf[kCodeLengthSymbols] = {};
        for (const LengthSymbol& s : symbols) ++cf[s.symbol];
        pad_symbols(cf, kCodeLengthSymbols);
        std::uint8_t cl_len[kCodeLengthSymbols];
        std::uint16_t cl_bits[kCodeLengthSymbols];
        code_lengths(cf, kCodeLengthSymbols, kCodeLengthBits, cl_len);
        canonical_codes(cl_len, kCodeLengthSymbols, cl_bits);
        int hclen = kCodeLengthSymbols;
        while (hclen > 4 && cl_len[kCodeLengthOrder[hclen - 1]] == 0) --hclen;
        std::uint64_t dynamic_bits = 3 + 5 + 5 + 4 + 3 * std::uint64_t(hclen) + extra_bits;
        for (const LengthSymbol& s : symbols) dynamic_bits += cl_len[s.symbol] + s.extra_bits;
        for (int s = 0; s < kLitLenSymbols; ++s) dynamic_bits += std::uint64_t(lit_freq[s]) * lit.len[s];
        for (int s = 0; s < kDistSymbols; ++s) dynamic_bits += std::uint64_t(dist_freq[s]) * dist.len[s];

        // stored: header and padding (up to 7 bits, counted in full), LEN and NLEN per chunk, the bytes
        const std::uint64_t chunks = std::max<std::uint64_t>(1, (raw_size + kMaxStored - 1) / kMaxStored);
        const std::uint64_t stored_bits = chunks * (3 + 7 + 32) + std::uint64_t(raw_size) * 8;

        BlockKind pick = kind_;
        if (pick == BlockKind::Auto) pick = stored_bits <= fixed_bits && stored_bits <= dynamic_bits ? BlockKind::Stored : fixed_bits <= dynamic_bits ? BlockKind::Fixed : BlockKind::Dynamic;
        if (pick == BlockKind::Stored) {
            out_.stored(raw, raw_size, final);
            return;
        }
        out_.put(final ? 1u : 0u, 1);
        if (pick == BlockKind::Fixed) {
            out_.put(1, 2);
            emit(tokens, count, fx.lit_bits, fx.lit_len, fx.dist_bits, fx.dist_len);
            out_.put(fx.lit_bits[kEndOfBlock], fx.lit_len[kEndOfBlock]);
            return;
        }
        out_.put(2, 2);
        out_.put(std::uint32_t(hlit - 257), 5);
        out_.put(std::uint32_t(hdist - 1), 5);
        out_.put(std::uint32_t(hclen - 4), 4);
        for (int i = 0; i < hclen; ++i) out_.put(cl_len[kCodeLengthOrder[i]], 3);
        for (const LengthSymbol& s : symbols) {
            out_.put(cl_bits[s.symbol], cl_len[s.symbol]);
            if (s.extra_bits) out_.put(s.extra_value, s.extra_bits);
        }
        emit(tokens, count, lit.bits, lit.len, dist.bits, dist.len);
        out_.put(lit.bits[kEndOfBlock], lit.len[kEndOfBlock]);
    }

private:
    void emit(const Token* tokens, std::size_t count, const std::uint16_t* lit_bits, const std::uint8_t* lit_len, const std::uint16_t* dist_bits, const std::uint8_t* dist_len) {
        const Tables& t = tables();
        for (std::size_t i = 0; i < count; ++i) {
            const Token k = tokens[i];
            if (k.dist == 0) {
                out_.put(lit_bits[k.value], lit_len[k.value]);
                continue;
            }
            const unsigned lc = t.length_code[k.value];
            const unsigned sym = 257 + lc;
            out_.put(lit_bits[sym] | std::uint32_t(k.value - kLenBase[lc]) << lit_len[sym], lit_len[sym] + kLenExtra[lc]);
            const unsigned dc = distance_code(k.dist);
            out_.put(dist_bits[dc] | std::uint32_t(k.dist - kDistBase[dc]) << dist_len[dc], dist_len[dc] + kDistExtra[dc]);
        }
    }

    BitWriter& out_;
    BlockKind kind_;
};

// --- LZ77 -----------------------------------------------------------------------------------------

struct Effort {
    int good, lazy, nice, chain;   // the meaning of zlib's configuration table: search shorter chains once a match this long
                                   // is held, no lazy search past a match this long (greedy: the longest match that is still
                                   // inserted into the hash), stop at a match this long, chain length
    bool lazy_matching;
};
constexpr Effort kEffort[10] = {{0, 0, 0, 0, false}, {4, 4, 8, 4, false},    {4, 5, 16, 8, false},   {4, 6, 32, 32, false}, {4, 4, 16, 16, true},
                                {8, 16, 32, 32, true}, {8, 16, 128, 128, true}, {8, 32, 128, 256, true}, {32, 128, 258, 1024, true}, {32, 258, 258, 4096, true}};

class Matcher {
public:
    Matcher(const std::uint8_t* data, std::size_t window_start, std::size_t end, const Effort& e)
        : d_(data), w_(window_start), end_(end), e_(e), head_(std::size_t(1) << kHashBits, 0), prev_(kWindow, 0) {}

    // Registers position i (its 3 bytes must lie before end) and returns the previous position with the same hash (+1; 0 = none).
    std::uint32_t insert(std::size_t i) {
        const std::uint32_t h = hash(i);
        const std::uint32_t old = head_[h];
        prev_[i & (kWindow - 1)] = old;
        head_[h] = std::uint32_t(i - w_) + 1;
        return old;
    }
    // Longest match for position i that is longer than `at_least` (given the chain head returned by insert); false when none.
    bool longest(std::size_t i, std::uint32_t head, unsigned at_least, unsigned& length, unsigned& distance) const {
        const unsigned max_len = unsigned(std::min<std::size_t>(258, end_ - i));
        unsigned best = at_least;
        if (best >= max_len) return false;
        int chain = e_.chain;
        if (at_least >= unsigned(e_.good)) chain >>= 2;
        const unsigned nice = std::min<unsigned>(unsigned(e_.nice), max_len);
        const std::uint8_t* s = d_ + i;
        std::size_t cand = std::size_t(head) - 1 + w_;
        bool found = false;
        for (;;) {
            const std::size_t dist = i - cand;
            if (dist > kWindow) break;
            const std::uint8_t* c = d_ + cand;
            if (c[best] == s[best] && c[0] == s[0]) {
                const unsigned l = match_length(c, s, max_len);
                if (l > best) {
                    best = l;
                    distance = unsigned(dist);
                    found = true;
                    if (l >= nice) break;
                }
            }
            if (--chain <= 0) break;
            const std::uint32_t p = prev_[cand & (kWindow - 1)];
            if (p == 0) break;
            const std::size_t next = std::size_t(p) - 1 + w_;
            if (next >= cand) break;   // the ring entry was overwritten by a newer position
            cand = next;
        }
        if (found) length = best;
        return found;
    }

private:
    std::uint32_t hash(std::size_t i) const {
        const std::uint32_t v = std::uint32_t(d_[i]) | std::uint32_t(d_[i + 1]) << 8 | std::uint32_t(d_[i + 2]) << 16;
        return (v * 0x9E3779B1u) >> (32 - kHashBits);
    }
    static unsigned match_length(const std::uint8_t* a, const std::uint8_t* b, unsigned max_len) {
        unsigned l = 0;
        while (l + 8 <= max_len) {
            std::uint64_t x, y;
            std::memcpy(&x, a + l, 8);
            std::memcpy(&y, b + l, 8);
            if (x != y) return l + unsigned(__builtin_ctzll(x ^ y)) / 8;
            l += 8;
        }
        while (l < max_len && a[l] == b[l]) ++l;
        return l;
    }

    const std::uint8_t* d_;
    std::size_t w_, end_;
    Effort e_;
    std::vector<std::uint32_t> head_, prev_;
};

// Compresses the input bytes [start, end) of `data` into blocks; `last` marks the end of the stream, otherwise the segment
// ends with an empty stored block.
std::vector<std::uint8_t> compress_segment(const std::uint8_t* data, std::size_t start, std::size_t end, bool last, const DeflateOptions& opt) {
    BitWriter out((end - start) / 2 + 1024);
    const Effort& e = kEffort[opt.level];
    const std::size_t window_start = start > kWindow ? start - kWindow : 0;
    Matcher m(data, window_start, end, e);
    for (std::size_t i = window_start; i < start; ++i)
        if (end - i >= 3) m.insert(i);

    std::vector<Token> tokens(kBlockTokens);
    std::size_t ntok = 0, block_start = start;   // block_start: first input byte of the tokens not yet written
    std::uint32_t lit_freq[kLitLenSymbols] = {}, dist_freq[kDistSymbols] = {};
    BlockWriter blocks(out, opt.blocks);
    std::size_t covered = start;   // input bytes the tokens so far stand for, from block_start
    auto flush = [&](bool final) {
        blocks.write(tokens.data(), ntok, lit_freq, dist_freq, data + block_start, covered - block_start, final);
        std::fill(lit_freq, lit_freq + kLitLenSymbols, 0u);
        std::fill(dist_freq, dist_freq + kDistSymbols, 0u);
        ntok = 0;
        block_start = covered;
    };
    auto literal = [&](std::uint8_t b) {
        tokens[ntok++] = {b, 0};
        ++lit_freq[b];
        ++covered;
        if (ntok == kBlockTokens) flush(false);
    };
    auto match = [&](unsigned len, unsigned dist) {
        tokens[ntok++] = {std::uint16_t(len), std::uint16_t(dist)};
        ++lit_freq[257 + tables().length_code[len]];
        ++dist_freq[distance_code(dist)];
        covered += len;
        if (ntok == kBlockTokens) flush(false);
    };
    // a match of 3 bytes that is far away costs more than three literals
    auto acceptable = [](unsigned len, unsigned dist) { return len > 3 || dist <= 4096; };

    std::size_t i = start;
    if (!e.lazy_matching) {
        while (i < end) {
            unsigned len = 0, dist = 0;
            std::uint32_t head = 0;
            if (end - i >= 3) head = m.insert(i);
            if (head && m.longest(i, head, 2, len, dist) && acceptable(len, dist)) {
                match(len, dist);
                if (int(len) <= e.lazy)
                    for (std::size_t k = i + 1; k < i + len; ++k)
                        if (end - k >= 3) m.insert(k);
                i += len;
            } else {
                literal(data[i]);
                ++i;
            }
        }
    } else {
        unsigned prev_len = 2, prev_dist = 0;   // the match found at i - 1 (length 2 = none)
        bool pending = false;                    // the byte at i - 1 is neither written nor part of a match yet
        while (i < end) {
            unsigned len = 2, dist = 0;
            std::uint32_t head = 0;
            if (end - i >= 3) head = m.insert(i);
            if (head && prev_len < unsigned(e.lazy)) {
                unsigned l = 0, d = 0;
                if (m.longest(i, head, prev_len, l, d) && acceptable(l, d)) { len = l; dist = d; }
            }
            if (prev_len >= 3 && len <= prev_len) {
                match(prev_len, prev_dist);
                const std::size_t stop = i - 1 + prev_len;
                for (std::size_t k = i + 1; k < stop; ++k)
                    if (end - k >= 3) m.insert(k);
                i = stop;
                pending = false;
                prev_len = 2;
            } else {
                if (pending) literal(data[i - 1]);
                pending = true;
                prev_len = len;
                prev_dist = dist;
                ++i;
            }
        }
        if (pending) literal(data[end - 1]);
    }
    flush(last);
    if (!last) {   // the empty stored block that ends the segment on a byte boundary
        out.put(0, 3);
        out.align();
        const std::uint8_t sync[4] = {0, 0, 0xFF, 0xFF};
        out.bytes(sync, 4);
    }
    return out.finish();
}

}  // namespace

std::vector<std::uint8_t> deflate(const std::uint8_t* data, std::size_t size, const DeflateOptions& options) {
    DeflateOptions opt = options;
    opt.level = std::clamp(opt.level, 0, 9);
    if (opt.level == 0 || opt.blocks == BlockKind::Stored) {
        BitWriter w(size + size / kMaxStored * 5 + 64);
        w.stored(data, size, true);
        return w.finish();
    }
    const std::size_t segments = std::max<std::size_t>(1, (size + kDeflateSegment - 1) / kDeflateSegment);
    std::vector<Slot<std::vector<std::uint8_t>>> piece(segments);
    parallel_for(segments, 1, opt.threads, [&](std::size_t b, std::size_t e) {
        for (std::size_t k = b; k < e; ++k) piece[k].value = compress_segment(data, k * kDeflateSegment, std::min(size, (k + 1) * kDeflateSegment), k + 1 == segments, opt);
    });
    if (segments == 1) return std::move(piece[0].value);
    std::vector<std::uint8_t> out;
    append_all(out, segments, [&](std::size_t k) -> const std::vector<std::uint8_t>& { return piece[k].value; }, opt.threads);
    return out;
}

}  // namespace cadcore::codec
