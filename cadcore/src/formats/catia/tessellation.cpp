#include "formats/catia/tessellation.hpp"

#include <algorithm>
#include <bit>
#include <cmath>
#include <cstring>
#include <exception>
#include <functional>
#include <string>

#include "cadcore/error.hpp"
#include "core/parallel.hpp"
#include "formats/catia/tessellation_format.hpp"

namespace cadcore::formats::catia {
namespace {

using namespace tess;
constexpr std::uint32_t kMaxCount = 50'000'000;

[[noreturn]] void bad(const std::string& what, std::size_t at) { fail(ErrorCode::Malformed, "CATIA tessellation: " + what, at); }

// Byte reader with the CFV3 stream-wide bit reader (refill words are taken inline).
class Reader {
public:
    Reader(ByteView s, Generation g) : s_(s), g_(g) {}

    std::size_t pos() const { return p_; }
    void seek(std::size_t p) { p_ = p; }
    Generation generation() const { return g_; }

    void need(std::size_t n) const {
        if (n > s_.size - p_) fail(ErrorCode::Truncated, "CATIA tessellation: stream ends inside a structure", p_);
    }
    std::uint8_t u8() { need(1); return s_.data[p_++]; }
    std::uint32_t u32() {
        need(4);
        p_ += 4;
        return load_le<std::uint32_t>(s_.data + p_ - 4);
    }
    std::uint32_t count() {  // P1g: one byte, or ff + u32le
        const std::uint8_t v = u8();
        return v == kLongCount ? u32() : v;
    }
    void floats(float* out, std::size_t n) {
        need(4 * n);
        if (n == 0) return;  // `out` may be the null data() of an empty vector
        std::memcpy(out, s_.data + p_, 4 * n);
        p_ += 4 * n;
    }
    void skip(std::size_t n) { need(n); p_ += n; }
    const std::uint8_t* here() const { return s_.data + p_; }

    std::uint32_t bits(int n) {
        std::uint32_t v = 0;
        for (int k = 0; k < n;) {
            if (left_ == 0) { word_ = u32(); left_ = 32; }
            const int take = std::min(n - k, left_);
            const std::uint32_t mask = take == 32 ? 0xffffffffu : ((1u << take) - 1);
            v |= (word_ & mask) << k;
            word_ = take == 32 ? 0 : word_ >> take;
            left_ -= take;
            k += take;
        }
        return v;
    }

private:
    ByteView s_;
    Generation g_;
    std::size_t p_ = 0;
    std::uint32_t word_ = 0;
    int left_ = 0;
};

// How one list stores its lengths and references.
struct Fields {
    Generation g;
    int width;  // CFV2: bytes per reference; CFV3: bits per field

    static Fields for_count(Generation g, std::uint32_t count) {
        if (g == Generation::Cfv3) return {g, cfv3_field_bits(count)};
        return {g, cfv2_reference_bytes(count)};
    }
    std::uint32_t length(Reader& r) const { return g == Generation::Cfv3 ? r.bits(width) : r.count(); }
    std::uint32_t ref(Reader& r) const {
        if (g == Generation::Cfv3) return r.bits(width);
        std::uint32_t v = 0;
        for (int k = 0; k < width; ++k) v = (v << 8) | r.u8();
        return v;
    }
};

void expect(Reader& r, std::uint8_t want, const char* what) {
    const std::size_t at = r.pos();
    if (r.u8() != want) bad(std::string("expected ") + what, at);
}

std::vector<float> points(Reader& r, std::uint32_t& count, std::uint32_t& normal_count) {
    const std::size_t at = r.pos();
    count = r.count();
    normal_count = r.count();
    if (count == 0 || count > kMaxCount || normal_count > count) bad("point list counts out of range", at);
    const std::uint8_t has_tex = r.u8();
    if (has_tex > 1 || r.u8() != 0 || r.u8() != 0) bad("point list flags", at);
    if (has_tex) {  // texture coordinates: no texture image is stored with them
        const std::uint8_t dims = r.u8();
        if (dims < 1 || dims > 4) bad("texture coordinate dimension", r.pos() - 1);
        r.skip(std::size_t(4) * dims * count);
    }
    const std::size_t eat = r.pos();
    const std::uint32_t encoding = r.generation() == Generation::Cfv3 ? r.bits(1) : r.u8();
    std::vector<float> xyz(std::size_t(count) * 3);
    if (encoding == kPointsRaw) {
        r.floats(xyz.data(), xyz.size());
    } else if (encoding == kPointsTable) {
        const std::size_t tl = (std::size_t(count) + 3) / 4;
        r.need(tl);
        const std::uint8_t* table = r.here();
        r.skip(tl);
        std::uint64_t need = 0;
        for (std::uint32_t i = 0; i < count; ++i) need += kOpWords[(table[i >> 2] >> ((i & 3) * 2)) & 3];
        const std::size_t wat = r.pos();
        if (r.count() != need) bad("point table word count does not match its opcodes", wat);
        std::vector<float> w(need);
        r.floats(w.data(), w.size());
        float x = 0, y = 0, z = 0;
        std::size_t q = 0;
        for (std::uint32_t i = 0; i < count; ++i) {
            switch ((table[i >> 2] >> ((i & 3) * 2)) & 3) {
                case kOpXyz: x = w[q]; y = w[q + 1]; z = w[q + 2]; q += 3; break;
                case kOpYz: y = w[q]; z = w[q + 1]; q += 2; break;
                case kOpZ: z = w[q]; q += 1; break;
                default: break;  // kOpRepeat: same position as the previous point
            }
            xyz[i * 3] = x; xyz[i * 3 + 1] = y; xyz[i * 3 + 2] = z;
        }
    } else {
        bad("point encoding " + std::to_string(encoding), eat);
    }
    for (float v : xyz)
        if (!std::isfinite(v)) bad("non-finite coordinate", at);
    return xyz;
}

// The normal block (tess::decode_normal). Per point when normal_count = count (every corpus node); a block of fewer
// normals has no established mapping to the points and is consumed unread.
std::vector<float> normals(Reader& r, std::uint32_t count, std::uint32_t normal_count) {
    if (normal_count == 0) return {};
    const std::size_t at = r.pos();
    const std::uint32_t m = r.count();
    r.need(std::size_t(m) * 2);
    const std::uint8_t* words = r.here();
    r.skip(std::size_t(m) * 2);
    const std::size_t nb = (std::size_t(normal_count) + 1) / 2;
    r.need(nb);
    const std::uint8_t* codes = r.here();
    r.skip(nb);
    if (normal_count != count) return {};
    std::vector<float> out(std::size_t(count) * 3);
    std::size_t q = 0;
    for (std::uint32_t i = 0; i < count; ++i) {
        const std::uint8_t code = (codes[i / 2] >> (4 * (i % 2))) & 15;
        std::int16_t a = 0, b = 0;
        if (code < kNormalAxis) {
            if (q + 2 > m) bad("normal block has fewer words than its codes take", at);
            a = std::int16_t(load_le<std::uint16_t>(words + 2 * q));
            b = std::int16_t(load_le<std::uint16_t>(words + 2 * q + 2));
            q += 2;
        } else if (code >= kNormalAxis + 6) {
            bad("normal code " + std::to_string(code), at);
        }
        decode_normal(code, a, b, &out[3 * std::size_t(i)]);
    }
    if (q != m) bad("normal block words do not match its codes", at);
    return out;
}

// Facet record -> triangles (strips alternate orientation, fans pivot on their first point).
std::vector<std::uint32_t> record(Reader& r, const Fields& f, std::uint32_t count) {
    const std::size_t at = r.pos();
    expect(r, kRecordStart, "facet record 01");
    const std::uint8_t mk = r.u8();
    if ((mk & 0xf0) != kRecordMarker) bad("facet record marker", at + 1);
    std::uint32_t c[3] = {0, 0, 0};
    for (int k = 0; k < 3; ++k)
        if (mk & (1 << k)) c[k] = r.count();
    expect(r, kLongCount, "ff before the reference count");
    const std::uint32_t n = r.u32();
    if (n > kMaxCount || c[0] > n || c[1] > n || c[2] > n) bad("facet record counts out of range", at);
    if (mk & kPlaneNormal) r.skip(12);  // planar face normal
    // Lengths and references are scratch, reused by the thread's next record; only the triangles are kept.
    static thread_local std::vector<std::uint32_t> strips, fans, refs;
    strips.resize(c[1]);
    fans.resize(c[2]);
    std::uint64_t sum = std::uint64_t(3) * c[0];
    for (auto& v : strips) sum += v = f.length(r);
    for (auto& v : fans) sum += v = f.length(r);
    if (sum != n) bad("strip and fan lengths do not add up to the reference count", at);
    refs.resize(n);
    if (f.g == Generation::Cfv2) {  // fixed-width big-endian references: bounds checked once for the list
        r.need(std::size_t(n) * f.width);
        const std::uint8_t* b = r.here();
        std::uint32_t* o = refs.data();
        std::uint32_t over = 0;  // a reference at or beyond the point list, found without a branch per reference
        switch (f.width) {
            case 1: for (std::uint32_t i = 0; i < n; ++i) over |= (o[i] = b[i]) >= count; break;
            case 2: for (std::uint32_t i = 0; i < n; ++i) over |= (o[i] = load_be<std::uint16_t>(b + 2 * std::size_t(i))) >= count; break;
            case 3: for (std::uint32_t i = 0; i < n; ++i) over |= (o[i] = (std::uint32_t(b[3 * std::size_t(i)]) << 16) | (std::uint32_t(b[3 * std::size_t(i) + 1]) << 8) | b[3 * std::size_t(i) + 2]) >= count; break;
            default: for (std::uint32_t i = 0; i < n; ++i) over |= (o[i] = load_be<std::uint32_t>(b + 4 * std::size_t(i))) >= count; break;
        }
        r.skip(std::size_t(n) * f.width);
        if (over) bad("reference beyond the point list", at);
    } else {
        for (auto& v : refs)
            if ((v = f.ref(r)) >= count) bad("reference beyond the point list", at);
    }
    std::vector<std::uint32_t> out(std::size_t(n) * 3);  // never more than 3 indices per reference; cut to the written length below
    std::uint32_t* w = out.data();
    auto emit = [&](std::uint32_t a, std::uint32_t b, std::uint32_t d) {
        w[0] = a; w[1] = b; w[2] = d;
        w += (a != b && b != d && a != d) * 3;
    };
    std::size_t k = 0;
    for (std::uint32_t t = 0; t < c[0]; ++t, k += 3) emit(refs[k], refs[k + 1], refs[k + 2]);
    for (auto len : strips) {
        for (std::uint32_t t = 0; t + 2 < len; ++t)
            t % 2 == 0 ? emit(refs[k + t], refs[k + t + 1], refs[k + t + 2]) : emit(refs[k + t + 1], refs[k + t], refs[k + t + 2]);
        k += len;
    }
    for (auto len : fans) {
        for (std::uint32_t t = 1; t + 1 < len; ++t) emit(refs[k], refs[k + t], refs[k + t + 1]);
        k += len;
    }
    out.resize(std::size_t(w - out.data()));
    return out;
}

struct Attribute {
    std::uint8_t flags;
    Color color;
};

Attribute attribute(Reader& r, bool edge) {
    const std::size_t at = r.pos();
    r.need(8);
    const std::uint8_t* a = r.here();
    const bool ok = a[2] == kAttributeTail[0] && a[3] == kAttributeTail[1] && (a[1] == kFaceAttribute || (edge && a[1] == kEdgeAttribute));
    if (!ok) bad(edge ? "edge attribute" : "face attribute", at);
    r.skip(8);
    return {a[0], Color{a[7], a[6], a[5], a[4]}};
}

// count = 0: a polyline node, whose face list may only hold explicit polylines.
void face_list(Reader& r, TessBody& body, std::uint32_t count) {
    const Fields f = Fields::for_count(r.generation(), count);
    float sag;
    r.floats(&sag, 1);
    const std::uint8_t nlod = r.u8();
    for (std::uint8_t k = 0; k < nlod; ++k) {  // coarse whole-body meshes: consumed, not shown
        record(r, f, count);
        r.skip(4);
        attribute(r, false);
    }
    const std::uint8_t groups = r.u8();
    for (std::uint8_t g = 0; g < groups; ++g) {
        const std::size_t at = r.pos();
        const std::uint8_t mode = r.u8(), type = r.u8();
        const std::uint32_t items = r.count();
        if (mode != kPerGroup && mode != kPerItem) bad("group attribute mode " + std::to_string(mode), at);
        if (items > kMaxCount) bad("group item count out of range", at);
        if (type == kFacetGroup) {
            const std::size_t first = body.faces.size();
            for (std::uint32_t i = 0; i < items; ++i) body.faces.push_back({record(r, f, count), 0, {}});
            const std::size_t attrs = mode == kPerItem ? items : 1;
            for (std::size_t i = 0; i < attrs; ++i) {
                const Attribute a = attribute(r, false);
                const std::size_t lo = mode == kPerItem ? first + i : first, hi = mode == kPerItem ? lo + 1 : body.faces.size();
                for (std::size_t j = lo; j < hi; ++j) body.faces[j].flags = a.flags, body.faces[j].color = a.color;
            }
        } else if (type <= 2) {
            if (mode != kPerGroup) bad("polyline group with per-item attributes", at);
            TessLines lines;
            for (std::uint32_t i = 0; i < items; ++i) {
                const std::size_t iat = r.pos();
                const std::uint8_t kind = r.u8();
                const std::uint32_t n = r.count();
                if (n > kMaxCount) bad("polyline length out of range", iat);
                std::vector<float> pts(std::size_t(n) * 3);
                if (kind == kIndexedPolyline) {  // indexed
                    for (std::uint32_t k = 0; k < n; ++k) {
                        const std::uint32_t v = f.ref(r);
                        if (v >= count) bad("polyline reference beyond the point list", iat);
                        std::copy_n(body.positions.data() + 3 * std::size_t(v), 3, pts.data() + 3 * std::size_t(k));
                    }
                } else if (kind == kExplicitPolyline) {
                    expect(r, kExplicitPoints, "01 after an explicit polyline length");
                    r.floats(pts.data(), pts.size());
                    for (float v : pts)
                        if (!std::isfinite(v)) bad("non-finite polyline coordinate", iat);
                } else {
                    bad("polyline item kind " + std::to_string(kind), iat);
                }
                lines.polylines.push_back(std::move(pts));
            }
            lines.color = attribute(r, true).color;
            body.lines.push_back(std::move(lines));
        } else {
            bad("group type " + std::to_string(type), at);
        }
    }
    if (count == 0 && !body.faces.empty()) bad("facets in a node without points", body.offset);
}

}  // namespace

namespace {

// A geometry or polyline node located by the scan: the tag offset and the framed end.
struct NodeSpan {
    std::size_t at;
    std::size_t end;
    bool geometry;
};

// Decodes the node at `n` with `r` (positioned anywhere); checks that it ends at its framed length.
TessBody decode_node(Reader& r, const NodeSpan& n) {
    r.seek(n.at + kTokenAt + 5);
    TessBody b;
    b.offset = n.at;
    if (n.geometry) {
        std::uint32_t count, normal_count;
        b.positions = points(r, count, normal_count);
        b.normals = normals(r, count, normal_count);
        face_list(r, b, count);
    } else {
        face_list(r, b, 0);
    }
    if (r.pos() != n.end) bad("node does not end at its framed length", r.pos());
    return b;
}

}  // namespace

std::vector<TessBody> decode_tessellation(ByteView s, Generation generation, unsigned threads) {
    // Scan: node tags and frames only. Each node is framed, so the next search starts at the framed end without
    // decoding the node. A scan error ends the scan; it is raised after the nodes before it have been decoded, so the
    // first error in stream order is the one reported, as in a front-to-back decode.
    std::vector<NodeSpan> nodes;
    std::exception_ptr scan_error;
    const std::string_view node(reinterpret_cast<const char*>(kNodeTag), 4);
    try {
        std::size_t pos = 0, n;
        while ((n = s.find(node, pos)) != ByteView::npos) {
            if (n + kTokenAt + 6 > s.size) bad("node header ends with the stream", n);
            const std::uint8_t* t = s.data + n + kTokenAt;
            // Only the list token ff ff {00|02} 00 {00|01} marks geometry; root, group and symbol
            // nodes carry other values there, and their children follow their header.
            const bool token = t[0] == kListToken[0] && t[1] == kListToken[1] && (t[2] == 0 || t[2] == 2) && t[3] == 0 && t[4] <= kGeometryLists;
            const bool geometry = token && t[4] == kGeometryLists, polyline = token && t[4] == 0 && t[5] != kLongCount;
            if (!geometry && !polyline) {
                pos = n + 4;
                continue;
            }
            // Geometry and polyline nodes are framed: ff u32le length, 7 bytes before the tag.
            if (n < kFrameBytes || s[n - kFrameBytes] != kFrame) bad("geometry node without framing", n);
            const std::uint32_t framed = load_le<std::uint32_t>(s.data + n - 6);
            const std::uint64_t end = n - kFrameBytes + std::uint64_t(framed);
            if (end > s.size) bad("framed node beyond the stream", n);
            nodes.push_back({n, std::size_t(end), geometry});
            pos = std::size_t(end);
        }
    } catch (...) {
        scan_error = std::current_exception();
    }

    std::vector<TessBody> bodies(nodes.size());
    // CFV3 carries one bit reader across the whole stream: its nodes are decoded in order by one reader. CFV2 nodes
    // are byte-aligned and independent: contiguous runs of nodes of similar byte size are decoded in parallel.
    const std::size_t pieces = generation == Generation::Cfv3 || nodes.size() < 2 ? 1 : std::min(nodes.size(), pieces_for(s.size, 1.5, threads));
    if (pieces <= 1) {
        Reader r(s, generation);
        for (std::size_t i = 0; i < nodes.size(); ++i) bodies[i] = decode_node(r, nodes[i]);
    } else {
        std::vector<std::function<void()>> tasks;
        std::size_t first = 0;
        for (std::size_t k = 0; k < pieces && first < nodes.size(); ++k) {
            // Piece k ends at the first node whose end passes (k + 1) / pieces of the stream.
            const std::size_t bound = s.size / pieces * (k + 1);
            std::size_t last = first + 1;
            while (last < nodes.size() && (k + 1 == pieces || nodes[last - 1].end < bound)) ++last;
            tasks.push_back([&, first, last] {
                Reader r(s, generation);
                for (std::size_t i = first; i < last; ++i) bodies[i] = decode_node(r, nodes[i]);
            });
            first = last;
        }
        run_all(tasks, threads);
    }
    if (scan_error) std::rethrow_exception(scan_error);
    return bodies;
}

void add_to_scene(std::vector<TessBody>&& bodies, const std::string& name, Scene& scene, std::uint32_t node) {
    for (auto& b : bodies) {
        for (const auto& lines : b.lines)
            for (auto& pts : lines.polylines) {
                Polyline pl;
                pl.color = lines.color;
                pl.points = std::move(pts);
                scene.nodes[node].polylines.push_back(std::uint32_t(scene.polylines.size()));
                scene.polylines.push_back(std::move(pl));
            }
        if (b.faces.empty()) continue;
        Mesh m;
        m.name = name + " @" + std::to_string(b.offset);
        bool any_solid = false, any_surface = false;
        for (const auto& f : b.faces) {
            const auto first = std::uint32_t(m.triangle_count());
            m.indices.insert(m.indices.end(), f.triangles.begin(), f.triangles.end());
            const auto count = std::uint32_t(m.triangle_count()) - first;
            if (!count) continue;
            m.groups.push_back({first, count, f.color});
            ((f.flags & kSolid) ? any_solid : any_surface) = true;
        }
        if (m.indices.empty()) continue;
        m.kind = any_solid && !any_surface ? BodyKind::Solid : any_surface && !any_solid ? BodyKind::Surface : BodyKind::Unknown;
        m.color = m.groups[0].color;
        m.positions = std::move(b.positions);
        m.normals = std::move(b.normals);
        scene.nodes[node].meshes.push_back(std::uint32_t(scene.meshes.size()));
        scene.meshes.push_back(std::move(m));
    }
}

}  // namespace cadcore::formats::catia
