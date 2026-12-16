// CATIA V5 .CATPart — the display tessellation stored in the file.
//
// Port of the Python reference decoder (catia/catv5); the byte grammar is
// documented in catia/README.md. Summary:
//   nested store   "V5_CFV2\0" + u32be catalog offset + u32be catalog length + ff*8;
//                  body = [origin + 32, origin + catalog offset)
//   point list     node "04 04 fd ff", token "ff ff 02 00 01" within 64 bytes, then
//                  P1g count, P1g edge bound, u8 has_tex, u8, u8, [u8 dims, f32*count*dims],
//                  u8 encoding (0 = 2-bit prefix table, 1 = raw xyz)
//   face list      f32 sag, u8 nLOD, nLOD x {record, f32, attribute}, u8 kind, "02 0a",
//                  P1g nFaces, nFaces facet records back to back, nFaces attributes
//                  "<flags> 04 04 ff A B G R" (flags 0x10 solid, 0x80 transparent)
//   facet record   01 <0x40|tri 1|strip 2|fan 4|normal 8> [P1g per kind] ff u32le n
//                  [f32x3 normal] [P1g per strip] [P1g per fan] n refs (u8 | u16be)
#include <algorithm>
#include <cmath>
#include <cstring>
#include <map>
#include <optional>
#include <string>
#include <vector>
#if defined(__x86_64__)
#include <immintrin.h>
#endif

#include "core/parallel.hpp"
#include "formats/catia/cgm.hpp"
#include "formats/catia/cgm_model.hpp"
#include "formats/catia/data.hpp"
#include "formats/catia/features.hpp"
#include "formats/registry.hpp"

namespace cadcore::formats {
namespace {

constexpr char kMagic[] = "V5_CFV2";  // followed by \0
constexpr std::uint8_t kNode[] = {0x04, 0x04, 0xfd, 0xff};
constexpr std::uint8_t kToken[] = {0xff, 0xff, 0x02, 0x00, 0x01};
constexpr std::uint32_t kMaxElements = 50'000'000;
constexpr std::uint32_t kMaxRefs = 50'000'000;

int sniff(ByteView d, std::string_view ext) {
    if (d.size < 8 || std::memcmp(d.data, kMagic, 8) != 0) return 0;
    if (ext == "catpart" || ext.empty()) return 2;
    // A part saved under another extension (a part as .CATProduct) is found by its content, which
    // reads the store. A .cgr is display data by definition, never a part document: the content
    // check would parse the store a second time before the CGR decoder does.
    if (ext == "cgr") return 1;
    return formats::catia::is_part_document(d) ? 3 : 1;
}

// --- low level --------------------------------------------------------------------------------

struct Span {
    const std::uint8_t* p;
    std::size_t n;
    std::uint8_t at(std::size_t i) const { return p[i]; }
};

bool read_count(Span s, std::size_t& pos, std::size_t limit, std::uint32_t& out) {
    if (pos >= limit) return false;
    std::uint8_t v = s.p[pos];
    if (v != 0xff) { out = v; ++pos; return true; }
    if (pos + 5 > limit) return false;
    out = load_le<std::uint32_t>(s.p + pos + 1);
    pos += 5;
    return true;
}
float f32(Span s, std::size_t pos) { return load_le<float>(s.p + pos); }
std::size_t find(Span s, const std::uint8_t* needle, std::size_t nlen, std::size_t from, std::size_t to) {
    if (to > s.n) to = s.n;
    if (from >= to || nlen > to - from) return std::string::npos;
    const std::size_t at = find_bytes(s.p + from, to - from, needle, nlen);
    return at == to - from ? std::string::npos : from + at;
}

// --- containers -------------------------------------------------------------------------------

struct Store { std::size_t origin, lo, hi; };

constexpr std::uint8_t kStoreMagic[8] = {'V', '5', '_', 'C', 'F', 'V', '2', 0};

// The nested store whose magic is at `pos`, when its header is valid.
void add_store(Span s, std::size_t pos, std::vector<Store>& out) {
    if (pos + 32 <= s.n && std::all_of(s.p + pos + 16, s.p + pos + 24, [](std::uint8_t b) { return b == 0xff; })) {
        std::size_t off = load_be<std::uint32_t>(s.p + pos + 8), len = load_be<std::uint32_t>(s.p + pos + 12);
        if (off > 32 && pos + off + len <= s.n) out.push_back({pos, pos + 32, pos + off});
    }
}

// Nested store magics (from byte 8: the outer store at 0 is not one) and point-list node candidates
// (kNode) starting in [lo, hi). Neither pattern can overlap itself, so chunks are scanned
// independently and every match is found once; both lists come out in file order.
void scan_scalar(Span s, std::size_t lo, std::size_t hi, std::vector<Store>& stores, std::vector<std::size_t>& nodes) {
    for (std::size_t pos = std::max<std::size_t>(lo, 8); (pos = find(s, kStoreMagic, 8, pos, std::min(s.n, hi + 7))) != std::string::npos && pos < hi; pos += 8)
        add_store(s, pos, stores);
    for (std::size_t pos = lo; (pos = find(s, kNode, 4, pos, std::min(s.n, hi + 3))) != std::string::npos && pos < hi; pos += 4) nodes.push_back(pos);
}

#if defined(__x86_64__) && (defined(__GNUC__) || defined(__clang__))
// Both patterns in one pass, 32 positions at a time: two anchor bytes of each are compared and the
// candidates checked in full. Two separate memchr scans read the file twice; this reads it once.
// Returns the first position not scanned (the rest is left to scan_scalar).
__attribute__((target("avx2"))) std::size_t scan_avx2(Span s, std::size_t lo, std::size_t hi, std::vector<Store>& stores, std::vector<std::size_t>& nodes) {
    const __m256i v = _mm256_set1_epi8('V'), two = _mm256_set1_epi8('2'), n4 = _mm256_set1_epi8(0x04), fd = _mm256_set1_epi8(char(0xfd));
    std::size_t i = lo;
    for (; i + 32 <= hi && i + 32 + 8 <= s.n; i += 32) {  // every load and full compare stays inside the file
        const __m256i x0 = _mm256_loadu_si256(reinterpret_cast<const __m256i*>(s.p + i));
        const __m256i x2 = _mm256_loadu_si256(reinterpret_cast<const __m256i*>(s.p + i + 2));
        const __m256i x6 = _mm256_loadu_si256(reinterpret_cast<const __m256i*>(s.p + i + 6));
        const __m256i ms = _mm256_and_si256(_mm256_cmpeq_epi8(x0, v), _mm256_cmpeq_epi8(x6, two));
        const __m256i mn = _mm256_and_si256(_mm256_cmpeq_epi8(x0, n4), _mm256_cmpeq_epi8(x2, fd));
        if (_mm256_testz_si256(_mm256_or_si256(ms, mn), _mm256_or_si256(ms, mn))) continue;
        for (std::uint32_t b = std::uint32_t(_mm256_movemask_epi8(ms)); b; b &= b - 1) {
            const std::size_t pos = i + std::size_t(__builtin_ctz(b));
            if (pos >= 8 && std::memcmp(s.p + pos, kStoreMagic, 8) == 0) add_store(s, pos, stores);
        }
        for (std::uint32_t b = std::uint32_t(_mm256_movemask_epi8(mn)); b; b &= b - 1) {
            const std::size_t pos = i + std::size_t(__builtin_ctz(b));
            if (std::memcmp(s.p + pos, kNode, 4) == 0) nodes.push_back(pos);
        }
    }
    return i;
}
#endif

void scan(Span s, std::size_t lo, std::size_t hi, std::vector<Store>& stores, std::vector<std::size_t>& nodes) {
#if defined(__x86_64__) && (defined(__GNUC__) || defined(__clang__))
    static const bool avx2 = __builtin_cpu_supports("avx2");
    if (avx2) lo = scan_avx2(s, lo, hi, stores, nodes);
#endif
    scan_scalar(s, lo, hi, stores, nodes);
}

// --- point lists ------------------------------------------------------------------------------

struct PointList {
    std::size_t node, end;
    std::uint32_t count;
    std::vector<float> xyz;
};

std::optional<PointList> decode_points(Span s, std::size_t node, std::size_t limit) {
    std::size_t tok = find(s, kToken, 5, node + 4, std::min(node + 4 + 64, limit));
    if (tok == std::string::npos) return std::nullopt;
    std::size_t p = tok + 5;
    std::uint32_t ec, eb;
    if (!read_count(s, p, limit, ec) || !read_count(s, p, limit, eb)) return std::nullopt;
    if (ec == 0 || ec > kMaxElements || p + 4 > limit) return std::nullopt;
    const std::uint8_t has_tex = s.at(p);
    if (has_tex > 1) return std::nullopt;
    p += 3;
    if (has_tex) {
        std::uint32_t dims = s.at(p++);
        if (dims < 1 || dims > 4 || p + std::size_t(4) * dims * ec > limit) return std::nullopt;
        p += std::size_t(4) * dims * ec;
    }
    if (p >= limit) return std::nullopt;
    const std::uint8_t enc = s.at(p++);
    PointList pl{node, 0, ec, {}};
    pl.xyz.resize(std::size_t(ec) * 3);
    if (enc == 0) {
        const std::size_t tl = (ec + 3) / 4;
        if (p + tl >= limit) return std::nullopt;
        const std::size_t table = p;
        p += tl;
        std::uint32_t words;
        if (!read_count(s, p, limit, words)) return std::nullopt;
        static constexpr int kWords[4] = {3, 0, 1, 2};
        std::uint64_t need = 0;
        for (std::uint32_t i = 0; i < ec; ++i) need += kWords[(s.at(table + (i >> 2)) >> ((i & 3) * 2)) & 3];
        if (need != words || p + std::size_t(4) * words > limit) return std::nullopt;
        float x = 0, y = 0, z = 0;
        std::size_t q = p;
        for (std::uint32_t i = 0; i < ec; ++i) {
            switch ((s.at(table + (i >> 2)) >> ((i & 3) * 2)) & 3) {
                case 0: x = f32(s, q); y = f32(s, q + 4); z = f32(s, q + 8); q += 12; break;
                case 3: y = f32(s, q); z = f32(s, q + 4); q += 8; break;
                case 2: z = f32(s, q); q += 4; break;
                default: break;  // opcode 1: same position as the previous element
            }
            pl.xyz[i * 3] = x; pl.xyz[i * 3 + 1] = y; pl.xyz[i * 3 + 2] = z;
        }
        pl.end = q;
    } else if (enc == 1) {
        if (p + std::size_t(12) * ec > limit) return std::nullopt;
        std::memcpy(pl.xyz.data(), s.p + p, std::size_t(12) * ec);
        pl.end = p + std::size_t(12) * ec;
    } else {
        return std::nullopt;
    }
    for (float v : pl.xyz)
        if (!std::isfinite(v) || std::fabs(v) >= 1e7f) return std::nullopt;
    return pl;
}

// --- facet records ----------------------------------------------------------------------------

// A facet record is read in place: its loop counts and references stay in the file bytes and are
// read again when the list is triangulated, so parsing a list allocates nothing per record.
struct Header {
    std::size_t offset, loops_at, refs_at;
    std::uint8_t marker;
    std::uint32_t triangles, n, strips, fans;  // strips, fans: numbers of loop counts at loops_at (strips first)
};

// Loop counts inside a record: single P1g bytes (V5R25+ files) or u16be (older releases, e.g. V5R17).
// The writer's choice is not recorded; find_face_list resolves it by exact parsing of the whole list.
enum class CountEnc { P1g, U16BE };

bool read_loop_count(Span s, std::size_t& p, std::size_t limit, CountEnc enc, std::uint32_t& out) {
    if (enc == CountEnc::P1g) return read_count(s, p, limit, out);
    if (p + 2 > limit) return false;
    out = (std::uint32_t(s.at(p)) << 8) | s.at(p + 1);
    p += 2;
    return true;
}

std::optional<Header> parse_header(Span s, std::size_t pos, std::size_t limit, CountEnc enc) {
    if (pos + 7 > limit || s.at(pos) != 0x01 || (s.at(pos + 1) & 0xf0) != 0x40) return std::nullopt;
    Header h{pos, 0, 0, s.at(pos + 1), 0, 0, 0, 0};
    std::size_t p = pos + 2;
    std::uint32_t c[3] = {0, 0, 0};
    for (int k = 0; k < 3; ++k)
        if (h.marker & (1 << k))
            if (!read_count(s, p, limit, c[k])) return std::nullopt;
    if (p + 5 > limit || s.at(p) != 0xff) return std::nullopt;
    h.n = load_le<std::uint32_t>(s.p + p + 1);
    p += 5;
    if (h.n > kMaxRefs || c[1] > h.n || c[2] > h.n) return std::nullopt;
    if (h.marker & 0x08) {
        if (p + 12 > limit) return std::nullopt;
        p += 12;
    }
    h.triangles = c[0];
    h.strips = c[1];
    h.fans = c[2];
    h.loops_at = p;
    std::uint64_t sum = std::uint64_t(3) * c[0];
    for (std::uint32_t k = 0, loops = c[1] + c[2]; k < loops; ++k) {
        std::uint32_t x;
        if (!read_loop_count(s, p, limit, enc, x)) return std::nullopt;
        sum += x;
    }
    if (sum != h.n) return std::nullopt;
    h.refs_at = p;
    return h;
}

struct Record {
    Header h;
    CountEnc enc;
    int width;  // bytes per reference
    std::size_t end;
};

// Big-endian reference i of W bytes: u8, u16be, u24be (element spaces above 65535), u32be.
template <int W>
std::uint32_t ref_at(const std::uint8_t* p, std::size_t i) {
    p += std::size_t(W) * i;
    if constexpr (W == 1) return p[0];
    else if constexpr (W == 2) return std::uint32_t(p[0]) << 8 | p[1];
    else if constexpr (W == 3) return std::uint32_t(p[0]) << 16 | std::uint32_t(p[1]) << 8 | p[2];
    else return std::uint32_t(p[0]) << 24 | std::uint32_t(p[1]) << 16 | std::uint32_t(p[2]) << 8 | p[3];
}

template <int W>
bool refs_below(const std::uint8_t* p, std::uint32_t n, std::uint32_t ec) {
    std::uint32_t m = 0;
    for (std::uint32_t i = 0; i < n; ++i) m = std::max(m, ref_at<W>(p, i));
    return n == 0 || m < ec;
}

std::uint32_t ref(const Record& r, const std::uint8_t* p, std::size_t i) {
    switch (r.width) {
        case 1: return ref_at<1>(p, i);
        case 2: return ref_at<2>(p, i);
        case 3: return ref_at<3>(p, i);
        default: return ref_at<4>(p, i);
    }
}

// The record of header `h` with references `width` bytes wide, when they all lie inside the element space.
std::optional<Record> read_record(Span s, const Header& h, CountEnc enc, int width, std::size_t limit, std::uint32_t ec) {
    const std::size_t end = h.refs_at + std::size_t(width) * h.n;
    if (end > limit) return std::nullopt;
    const std::uint8_t* p = s.p + h.refs_at;  // all of [refs_at, end) is inside, checked above
    const bool ok = width == 1   ? refs_below<1>(p, h.n, ec)
                    : width == 2 ? refs_below<2>(p, h.n, ec)
                    : width == 3 ? refs_below<3>(p, h.n, ec)
                                 : refs_below<4>(p, h.n, ec);
    if (!ok) return std::nullopt;
    return Record{h, enc, width, end};
}

bool is_attr(Span s, std::size_t pos, std::size_t limit) {
    return pos + 8 <= limit && s.at(pos + 1) == 0x04 && s.at(pos + 2) == 0x04 && s.at(pos + 3) == 0xff;
}

// The loop counts of a parsed record (strips, then fans), read again from the bytes.
template <class F>
void each_loop(Span s, const Record& r, F&& f) {
    std::size_t p = r.h.loops_at;
    for (std::uint32_t k = 0, loops = r.h.strips + r.h.fans; k < loops; ++k) {
        std::uint32_t x = 0;
        read_loop_count(s, p, r.h.refs_at, r.enc, x);  // parsed before: cannot fail
        f(k < r.h.strips, x);
    }
}

template <int W>
void triangulate_w(Span s, const Record& r, std::vector<std::uint32_t>& out) {
    const std::uint8_t* f = s.p + r.h.refs_at;
    std::size_t k = 0;
    auto emit = [&](std::uint32_t a, std::uint32_t b, std::uint32_t c) {
        if (a != b && b != c && a != c) {
            out.push_back(a);
            out.push_back(b);
            out.push_back(c);
        }
    };
    for (std::uint32_t t = 0; t < r.h.triangles; ++t, k += 3) emit(ref_at<W>(f, k), ref_at<W>(f, k + 1), ref_at<W>(f, k + 2));
    each_loop(s, r, [&](bool strip, std::uint32_t c) {
        if (strip)
            for (std::uint32_t t = 0; t + 2 < c; ++t)
                t % 2 == 0 ? emit(ref_at<W>(f, k + t), ref_at<W>(f, k + t + 1), ref_at<W>(f, k + t + 2))
                           : emit(ref_at<W>(f, k + t + 1), ref_at<W>(f, k + t), ref_at<W>(f, k + t + 2));
        else
            for (std::uint32_t t = 1; t + 1 < c; ++t) emit(ref_at<W>(f, k), ref_at<W>(f, k + t), ref_at<W>(f, k + t + 1));
        k += c;
    });
}

void triangulate(Span s, const Record& r, std::vector<std::uint32_t>& out) {
    switch (r.width) {
        case 1: triangulate_w<1>(s, r, out); break;
        case 2: triangulate_w<2>(s, r, out); break;
        case 3: triangulate_w<3>(s, r, out); break;
        default: triangulate_w<4>(s, r, out);
    }
}

// Upper bound of the triangles of a record (triangulate drops degenerate ones).
std::size_t max_triangles(Span s, const Record& r) {
    std::size_t n = r.h.triangles;
    each_loop(s, r, [&](bool, std::uint32_t c) { n += c > 2 ? c - 2 : 0; });
    return n;
}

// --- face lists -------------------------------------------------------------------------------

struct Face {
    Record rec;
    std::uint8_t flags;
    Color color;
};

std::optional<std::vector<Record>> parse_records(Span s, std::size_t pos, std::size_t limit, std::uint32_t ec, std::uint32_t count, CountEnc enc,
                                                  std::size_t& end) {
    std::vector<Record> out;
    out.reserve(count);
    std::optional<Header> h = parse_header(s, pos, limit, enc);
    for (std::uint32_t k = 0; k < count; ++k) {
        if (!h) return std::nullopt;
        const bool last = k + 1 == count;
        std::optional<Record> chosen;
        std::optional<Header> chosen_next;
        int options = 0;
        // Narrowest width able to address the element space, up to 4 bytes; a record may also use a
        // wider width. A width is an option when what follows it is valid (checked first: cheap) and
        // all its references are inside the element space.
        const int min_width = ec <= 0x100 ? 1 : ec <= 0x10000 ? 2 : ec <= 0x1000000 ? 3 : 4;
        for (int w = h->n == 0 ? 1 : min_width; w <= (h->n == 0 ? 1 : 4); ++w) {
            const std::size_t rec_end = h->refs_at + std::size_t(w) * h->n;
            if (rec_end > limit) continue;
            std::optional<Header> next;
            if (last ? !is_attr(s, rec_end, limit) : !(next = parse_header(s, rec_end, limit, enc))) continue;
            const auto r = read_record(s, *h, enc, w, limit, ec);
            if (!r) continue;
            chosen = r;
            chosen_next = next;
            ++options;
        }
        if (options != 1) return std::nullopt;
        pos = chosen->end;
        out.push_back(*chosen);
        h = chosen_next;
    }
    end = pos;
    return out;
}

// Same records: ends, triangle counts, loop counts and reference values.
bool same_records(Span s, const std::vector<Record>& a, const std::vector<Record>& b) {
    if (a.size() != b.size()) return false;
    auto loops = [&](const Record& r) {
        std::vector<std::pair<bool, std::uint32_t>> v;
        each_loop(s, r, [&](bool strip, std::uint32_t c) { v.emplace_back(strip, c); });
        return v;
    };
    auto refs = [&](const Record& r) {
        std::vector<std::uint32_t> v(r.h.n);
        for (std::uint32_t i = 0; i < r.h.n; ++i) v[i] = ref(r, s.p + r.h.refs_at, i);
        return v;
    };
    for (std::size_t i = 0; i < a.size(); ++i)
        if (a[i].end != b[i].end || a[i].h.triangles != b[i].h.triangles || loops(a[i]) != loops(b[i]) || refs(a[i]) != refs(b[i])) return false;
    return true;
}

struct FaceList {
    std::vector<Face> faces;
};

// `file_enc`: the loop-count encoding once a list of this file has shown it (only lists with
// strips or fans can: the writer uses one encoding throughout); later lists are parsed with it
// alone, and with both only when they do not parse with it.
std::optional<FaceList> find_face_list(Span s, std::size_t start, std::size_t limit, std::uint32_t ec, std::optional<CountEnc>& file_enc) {
    static const std::uint8_t marker[2] = {0x02, 0x0a};
    std::size_t pos = start;
    while ((pos = find(s, marker, 2, pos, limit)) != std::string::npos) {
        std::size_t rp = pos + 2;
        std::uint32_t count = 0;
        if (read_count(s, rp, limit, count) && count >= 1 && count <= 10'000'000) {
            std::size_t attr = 0;
            std::optional<std::vector<Record>> recs;
            if (file_enc) recs = parse_records(s, rp, limit, ec, count, *file_enc, attr);
            if (!recs) {
                std::size_t a1 = 0, a2 = 0;
                auto by_p1g = parse_records(s, rp, limit, ec, count, CountEnc::P1g, a1);
                // without strips and fans no loop count is read, so the u16 reading is the same list
                const bool loops = by_p1g && std::any_of(by_p1g->begin(), by_p1g->end(), [](const Record& r) { return r.h.strips || r.h.fans; });
                auto by_u16 = by_p1g && !loops ? std::optional<std::vector<Record>>{} : parse_records(s, rp, limit, ec, count, CountEnc::U16BE, a2);
                if (by_p1g && by_u16) {
                    // Lists without strips or fans read identically under both encodings; anything else is a real conflict.
                    if (a1 != a2 || !same_records(s, *by_p1g, *by_u16)) fail(ErrorCode::Malformed, "face list parses differently under both loop-count encodings", rp);
                } else if ((by_p1g && loops) || (!by_p1g && by_u16)) {  // only lists with loops show the encoding
                    file_enc = by_p1g ? CountEnc::P1g : CountEnc::U16BE;
                }
                if (by_p1g) { recs = std::move(by_p1g); attr = a1; }
                else if (by_u16) { recs = std::move(by_u16); attr = a2; }
            }
            if (recs) {
                FaceList fl;
                bool complete = true;
                for (auto& r : *recs) {
                    if (!is_attr(s, attr, limit)) { complete = false; break; }
                    fl.faces.push_back({r, s.at(attr), Color{s.at(attr + 7), s.at(attr + 6), s.at(attr + 5), s.at(attr + 4)}});
                    attr += 8;
                }
                if (complete) return fl;
            }
        }
        ++pos;
    }
    return std::nullopt;
}

// The warning for a part with no stored tessellation: whether it has a CGMGeom stream, which only decode_brep
// (cadcore/brep.hpp) turns into geometry.
std::string exact_brep_only(ByteView file) {
    const auto found = formats::catia::cgm::locate_stream(file);
    if (!found.data) return "no stored tessellation and no exact B-rep: " + found.why;
    return "exact B-rep only; decode with decode_brep";
}

Scene decode(ByteView d, const DecodeOptions& options) {
    if (d.size < 8 || std::memcmp(d.data, kMagic, 8) != 0) fail(ErrorCode::Malformed, "missing V5_CFV2 magic");
    const Span s{d.data, d.size};
    const unsigned threads = options.threads;
    constexpr std::size_t kChunk = 4 << 20;  // bytes per scan task

    // 1. One pass over the file in chunks: nested store headers and point-list node candidates
    //    (kNode, which cannot overlap itself; a match may start in a chunk and end in the next).
    const std::size_t nchunks = (s.n + kChunk - 1) / kChunk;
    std::vector<std::vector<Store>> found(nchunks);
    std::vector<std::vector<std::size_t>> hits(nchunks);
    parallel_for(nchunks, 1, threads, [&](std::size_t b0, std::size_t e0) {
        for (std::size_t c = b0; c < e0; ++c) {
            const std::size_t lo = c * kChunk, hi = std::min(s.n, lo + kChunk);
            scan(s, lo, hi, found[c], hits[c]);
        }
    });
    std::vector<Store> stores;
    for (auto& f : found) stores.insert(stores.end(), f.begin(), f.end());
    auto innermost = [&](std::size_t off) -> const Store* {
        const Store* best = nullptr;
        for (const auto& st : stores)
            if (st.lo <= off && off < st.hi && (!best || st.hi - st.lo < best->hi - best->lo)) best = &st;
        return best;
    };
    // Point-list nodes: the candidates inside a store, decoded independently.
    std::vector<std::size_t> nodes;
    for (auto& h : hits)
        for (const std::size_t pos : h)
            if (const Store* st = innermost(pos); st && pos + 4 <= st->hi) nodes.push_back(pos);
    std::vector<std::optional<PointList>> decoded(nodes.size());
    parallel_for(nodes.size(), 64, threads, [&](std::size_t b0, std::size_t e0) {
        for (std::size_t i = b0; i < e0; ++i) decoded[i] = decode_points(s, nodes[i], innermost(nodes[i])->hi);
    });
    std::vector<PointList> lists;
    for (auto& pl : decoded)
        if (pl) lists.push_back(std::move(*pl));

    // 2. Face list of each point list (up to the next list), converted to a mesh.
    std::vector<std::optional<Mesh>> meshes(lists.size());
    parallel_for(lists.size(), 16, threads, [&](std::size_t b0, std::size_t e0) {
        std::optional<CountEnc> file_enc;  // learned per range: one writer, one encoding
        for (std::size_t i = b0; i < e0; ++i) {
            auto& pl = lists[i];
            std::size_t limit = innermost(pl.node)->hi;
            if (i + 1 < lists.size()) limit = std::min(limit, lists[i + 1].node);
            auto fl = find_face_list(s, pl.end, limit, pl.count, file_enc);
            if (!fl) continue;
            Mesh m;
            m.name = "body @" + std::to_string(pl.node);
            m.positions = std::move(pl.xyz);  // each list belongs to one range: not read again
            bool any_solid = false, any_surface = false;
            std::size_t tris = 0;
            for (const auto& f : fl->faces) tris += max_triangles(s, f.rec);
            m.indices.reserve(3 * tris);
            m.groups.reserve(fl->faces.size());
            for (const auto& f : fl->faces) {
                const auto first = std::uint32_t(m.triangle_count());
                triangulate(s, f.rec, m.indices);
                m.groups.push_back({first, std::uint32_t(m.triangle_count()) - first, f.color});
                if (f.rec.h.n) ((f.flags & 0x10) ? any_solid : any_surface) = true;
            }
            m.kind = any_solid && !any_surface ? BodyKind::Solid : any_surface && !any_solid ? BodyKind::Surface : BodyKind::Unknown;
            if (!m.groups.empty()) m.color = m.groups[0].color;
            meshes[i] = std::move(m);
        }
    });

    Scene scene;
    scene.format = "catpart";
    std::size_t without_faces = 0;
    for (auto& m : meshes) {
        if (m) scene.meshes.push_back(std::move(*m));
        else ++without_faces;
    }
    if (without_faces) scene.warnings.push_back(std::to_string(without_faces) + " point lists without a face list");
    if (scene.meshes.empty()) {
        scene.warnings.push_back(exact_brep_only(d));
        if (options.exact_brep) {
            // the exact geometry for the caller to mesh; a part whose B-rep cannot be read keeps the warning alone
            const char* stage = "locate";
            try {
                namespace cgm = formats::catia::cgm;
                const auto stream_found = cgm::locate_stream(d);
                if (stream_found.data) {
                    stage = "frame";
                    const cgm::Stream st = cgm::frame(ByteView(stream_found.data->data(), stream_found.data->size()));
                    std::vector<std::vector<std::uint32_t>> shown;
                    stage = "see_body_lists";
                    try { shown = cgm::see_body_lists(d); } catch (const DecodeError&) {}
                    stage = "decode";
                    BrepPart p;
                    p.warning = scene.warnings.back();
                    const cgm::Ir ir = cgm::decode(st, shown);
                    stage = "serialize";
                    p.ir = cgm::serialize(ir);
                    scene.brep_parts.push_back(std::move(p));
                }
            } catch (const std::exception& e) { scene.warnings.push_back(std::string("exact B-rep not readable (") + stage + "): " + e.what()); }
            catch (...) { scene.warnings.push_back(std::string("exact B-rep not readable (") + stage + ")"); }
        }
    }
    // the feature tree (read-only; a part whose container is not OSMX or not readable has none)
    if (auto pf = formats::catia::read_part_features(d)) scene.part_features.push_back(std::move(*pf));
    return scene;
}

}  // namespace

const Decoder& catpart() {
    static const SimpleDecoder d({"catpart", "CATIA V5 Part (stored tessellation)", {"catpart"}}, sniff, decode);
    return d;
}

}  // namespace cadcore::formats
