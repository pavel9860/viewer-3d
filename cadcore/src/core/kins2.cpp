// KINS v2 writer (see kins2.hpp). The byte layout and every rounding step follow kernel/meshio/src/kins2.rs.
#include "cadcore/kins2.hpp"

#include <algorithm>
#include <cmath>
#include <cstring>

namespace cadcore {
namespace {

using Bytes = std::vector<std::uint8_t>;
constexpr std::size_t kBlock = 64;
constexpr std::size_t kHeader = 92, kEntry = 32;

void put32(Bytes& b, std::uint32_t x) { for (int i = 0; i < 4; ++i) b.push_back(std::uint8_t(x >> (8 * i))); }
void putf32(Bytes& b, float x) { std::uint32_t u; std::memcpy(&u, &x, 4); put32(b, u); }
void putf64(Bytes& b, double x) { std::uint64_t u; std::memcpy(&u, &x, 8); for (int i = 0; i < 8; ++i) b.push_back(std::uint8_t(u >> (8 * i))); }
std::uint32_t zig(std::int32_t d) { return (std::uint32_t(d) << 1) ^ std::uint32_t(d >> 31); }
void varint(Bytes& b, std::uint32_t x) { while (x >= 0x80) { b.push_back(std::uint8_t((x & 0x7f) | 0x80)); x >>= 7; } b.push_back(std::uint8_t(x)); }
double round_half_up(double x) { return std::floor(x + 0.5); }

// `cols` interleaved u16 columns of `n` values: per column and block the bit width and the bit-packed zigzag deltas
void columns(Bytes& out, const std::vector<std::uint16_t>& v, std::size_t n, std::size_t cols) {
    for (std::size_t c = 0; c < cols; ++c) {
        std::int32_t prev = 0;
        for (std::size_t b = 0; b < n; b += kBlock) {
            const std::size_t m = std::min(kBlock, n - b);
            std::uint32_t z[kBlock];
            unsigned w = 0;
            for (std::size_t i = 0; i < m; ++i) {
                const std::int32_t x = v[(b + i) * cols + c];
                z[i] = zig(x - prev);
                prev = x;
                unsigned bits = 0;
                while (bits < 32 && (z[i] >> bits)) ++bits;
                w = std::max(w, bits);
            }
            out.push_back(std::uint8_t(w));
            if (w == 0) continue;
            std::uint64_t acc = 0;
            unsigned bits = 0;
            for (std::size_t i = 0; i < m; ++i) {
                acc |= std::uint64_t(z[i]) << bits;
                bits += w;
                while (bits >= 8) { out.push_back(std::uint8_t(acc)); acc >>= 8; bits -= 8; }
            }
            if (bits > 0) out.push_back(std::uint8_t(acc));
        }
    }
}

std::uint16_t quant(double x, double lo, double hi) {
    const double ext = hi - lo;
    if (!(ext > 0.0)) return 0;
    const double qm = double((1u << kKinsQuantBits) - 1);
    return std::uint16_t(std::min(std::max(round_half_up((x - lo) / ext * qm), 0.0), qm));
}

}  // namespace

std::vector<std::uint8_t> kins2_bytes(const KinsPart& part, const std::string& tree, std::uint32_t faces, float chord) {
    const std::size_t nvIn = part.pos.size() / 3, nt = part.tri.size() / 3;
    // the part's box over all its positions (f32 values, as the Rust side takes them)
    double lo[3] = {1.7976931348623157e308, 1.7976931348623157e308, 1.7976931348623157e308}, hi[3] = {-1.7976931348623157e308, -1.7976931348623157e308, -1.7976931348623157e308};
    for (std::size_t i = 0; i < nvIn; ++i)
        for (int k = 0; k < 3; ++k) { const double x = part.pos[3 * i + k]; lo[k] = std::min(lo[k], x); hi[k] = std::max(hi[k], x); }
    if (nvIn == 0) for (int k = 0; k < 3; ++k) lo[k] = hi[k] = 0.0;

    // vertices in order of first use
    std::vector<std::int64_t> renum(nvIn, -1);
    std::vector<std::uint32_t> order, idx(3 * nt);
    for (std::size_t c = 0; c < 3 * nt; ++c) {
        const std::uint32_t v = part.tri[c];
        if (renum[v] < 0) { renum[v] = std::int64_t(order.size()); order.push_back(v); }
        idx[c] = std::uint32_t(renum[v]);
    }
    const std::size_t nv = order.size();
    std::vector<std::uint16_t> q(3 * nv);
    for (std::size_t i = 0; i < nv; ++i)
        for (int k = 0; k < 3; ++k) q[3 * i + k] = quant(double(part.pos[3 * order[i] + k]), lo[k], hi[k]);
    Bytes s0, s2, s3;
    columns(s0, q, nv, 3);
    std::uint32_t next = 0;
    for (std::uint32_t i : idx) { if (i == next) { varint(s2, 0); ++next; } else varint(s2, next - i); }
    std::int64_t prev = 0;
    for (std::size_t t = 0; t < nt; ++t) { const std::int64_t f = part.face[t]; varint(s3, zig(std::int32_t(f - prev))); prev = f; }

    Bytes pbox;
    for (int k = 0; k < 3; ++k) putf64(pbox, lo[k]);
    for (int k = 0; k < 3; ++k) putf64(pbox, hi[k]);
    Bytes chunk;
    putf32(chunk, 0.0f);
    for (std::uint32_t l : {std::uint32_t(s0.size()), 0u, std::uint32_t(s2.size()), std::uint32_t(s3.size()), 0u}) put32(chunk, l);
    chunk.insert(chunk.end(), s0.begin(), s0.end());
    chunk.insert(chunk.end(), s2.begin(), s2.end());
    chunk.insert(chunk.end(), s3.begin(), s3.end());
    Bytes inst;
    put32(inst, 0); put32(inst, 0);
    for (int r = 0; r < 3; ++r) for (int c = 0; c < 3; ++c) putf64(inst, r == c ? 1.0 : 0.0);
    for (int k = 0; k < 3; ++k) putf64(inst, 0.0);

    struct E { const char* tag; std::uint32_t a, b; const Bytes* data; };
    const Bytes treeBytes(tree.begin(), tree.end());
    std::vector<E> es = {{"PBOX", 0, 0, &pbox}, {"CHNK", std::uint32_t(nv), std::uint32_t(nt), &chunk}, {"INST", 0, 0, &inst}};
    if (!tree.empty()) es.push_back({"TREE", 0, 0, &treeBytes});

    Bytes b = {'K', 'I', 'N', '2'};
    for (std::uint32_t x : {2u, 1u, 1u, 1u, faces, kKinsQuantBits, kKinsNormalBits}) put32(b, x);
    putf32(b, chord);
    // the box of the placed mesh: the identity places the part as it is
    for (int k = 0; k < 3; ++k) putf64(b, lo[k]);
    for (int k = 0; k < 3; ++k) putf64(b, hi[k]);
    const std::size_t base = kHeader + kEntry * es.size();
    put32(b, std::uint32_t(es.size()));
    put32(b, std::uint32_t(base));
    std::size_t off = base;
    for (const E& e : es) {
        b.insert(b.end(), e.tag, e.tag + 4);
        for (std::uint32_t x : {0u, 0u, std::uint32_t(off), std::uint32_t(e.data->size()), e.a, e.b, 0u}) put32(b, x);
        off += (e.data->size() + 3) & ~std::size_t(3);
    }
    for (const E& e : es) {
        b.insert(b.end(), e.data->begin(), e.data->end());
        while (b.size() % 4) b.push_back(0);
    }
    return b;
}

}  // namespace cadcore
