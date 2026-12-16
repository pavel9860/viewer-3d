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

// Octahedral code of a unit normal in NORMAL_BITS per component (kernel/meshio/src/kins2.rs `oct`).
void oct(const double n[3], std::uint16_t out[2]) {
    double s = std::abs(n[0]) + std::abs(n[1]) + std::abs(n[2]);
    if (s == 0.0) s = 1.0;
    double u = n[0] / s, v = n[1] / s;
    if (n[2] < 0.0) {
        const double ou = u;
        u = (1.0 - std::abs(v)) * (ou >= 0.0 ? 1.0 : -1.0);
        v = (1.0 - std::abs(ou)) * (v >= 0.0 ? 1.0 : -1.0);
    }
    const double m = double((1u << kKinsNormalBits) - 1);
    out[0] = std::uint16_t(round_half_up((u * 0.5 + 0.5) * m));
    out[1] = std::uint16_t(round_half_up((v * 0.5 + 0.5) * m));
}

}  // namespace

std::vector<std::uint8_t> kins2_bytes(const KinsPart& part, const std::string& tree, std::uint32_t faces, float chord) {
    const std::size_t nvIn = part.pos.size() / 3, nt = part.tri.size() / 3;
    // the part's box over all its positions (f32 values, as the Rust side takes them)
    double lo[3] = {1.7976931348623157e308, 1.7976931348623157e308, 1.7976931348623157e308}, hi[3] = {-1.7976931348623157e308, -1.7976931348623157e308, -1.7976931348623157e308};
    for (std::size_t i = 0; i < nvIn; ++i)
        for (int k = 0; k < 3; ++k) { const double x = part.pos[3 * i + k]; lo[k] = std::min(lo[k], x); hi[k] = std::max(hi[k], x); }
    if (nvIn == 0) for (int k = 0; k < 3; ++k) lo[k] = hi[k] = 0.0;

    // vertices in order of first use; with normals, split by corner-normal class (an entry is a position with the normal that
    // started it, a corner joins the first entry of its vertex whose normal is within the split angle)
    const bool has_n = nt > 0 && part.nrm.size() == 9 * nt;
    const double cos_split = std::cos(kKinsNormalSplitDeg * 3.14159265358979323846 / 180.0);
    struct Entry { std::uint32_t v; double n[3]; };
    std::vector<Entry> entries;
    std::vector<std::vector<std::uint32_t>> per(nvIn);
    std::vector<std::int64_t> renum;
    std::vector<std::uint32_t> order, idx(3 * nt);
    for (std::size_t c = 0; c < 3 * nt; ++c) {
        const std::uint32_t v = part.tri[c];
        double n[3] = {0, 0, 0};
        if (has_n) {
            const double x = part.nrm[3 * c], y = part.nrm[3 * c + 1], z = part.nrm[3 * c + 2];
            double len = std::sqrt(x * x + y * y + z * z);
            if (len == 0.0) len = 1.0;
            n[0] = x / len; n[1] = y / len; n[2] = z / len;
        }
        std::size_t found = std::size_t(-1);
        for (const std::uint32_t e : per[v]) {
            const double* q = entries[e].n;
            if (!has_n || q[0] * n[0] + q[1] * n[1] + q[2] * n[2] >= cos_split) { found = e; break; }
        }
        if (found == std::size_t(-1)) {
            found = entries.size();
            entries.push_back({v, {n[0], n[1], n[2]}});
            per[v].push_back(std::uint32_t(found));
            renum.push_back(-1);
        }
        if (renum[found] < 0) { renum[found] = std::int64_t(order.size()); order.push_back(std::uint32_t(found)); }
        idx[c] = std::uint32_t(renum[found]);
    }
    const std::size_t nv = order.size();
    std::vector<std::uint16_t> q(3 * nv), nq(has_n ? 2 * nv : 0);
    for (std::size_t i = 0; i < nv; ++i) {
        const Entry& e = entries[order[i]];
        for (int k = 0; k < 3; ++k) q[3 * i + k] = quant(double(part.pos[3 * e.v + k]), lo[k], hi[k]);
        if (has_n) oct(e.n, &nq[2 * i]);
    }
    Bytes s0, s1, s2, s3;
    columns(s0, q, nv, 3);
    if (has_n) columns(s1, nq, nv, 2);
    std::uint32_t next = 0;
    for (std::uint32_t i : idx) { if (i == next) { varint(s2, 0); ++next; } else varint(s2, next - i); }
    std::int64_t prev = 0;
    for (std::size_t t = 0; t < nt; ++t) { const std::int64_t f = part.face[t]; varint(s3, zig(std::int32_t(f - prev))); prev = f; }

    Bytes pbox;
    for (int k = 0; k < 3; ++k) putf64(pbox, lo[k]);
    for (int k = 0; k < 3; ++k) putf64(pbox, hi[k]);
    Bytes chunk;
    putf32(chunk, 0.0f);
    for (std::uint32_t l : {std::uint32_t(s0.size()), std::uint32_t(s1.size()), std::uint32_t(s2.size()), std::uint32_t(s3.size()), 0u}) put32(chunk, l);
    chunk.insert(chunk.end(), s0.begin(), s0.end());
    chunk.insert(chunk.end(), s1.begin(), s1.end());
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
