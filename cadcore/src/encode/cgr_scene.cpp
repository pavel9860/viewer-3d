#include "encode/cgr_scene.hpp"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <limits>

#include "core/parallel.hpp"
#include "encode/common.hpp"
#include "formats/catia/cgr_document.hpp"
#include "formats/catia/tessellation_format.hpp"

namespace cadcore::enc::cgr_file {
namespace {

namespace tess = formats::catia::tess;
namespace doc = formats::catia::cgr;
using Bytes = std::vector<std::uint8_t>;

constexpr float kSag = 1.0f;  // the face list's f32 sag of every node of the corpus CGRs but 18 (whose value is 0) and 17 others

void put_u8(Bytes& b, std::uint8_t v) { b.push_back(v); }
void put_u32le(Bytes& b, std::uint32_t v) {
    for (int k = 0; k < 4; ++k) b.push_back(std::uint8_t(v >> (8 * k)));
}
void put_f32(Bytes& b, float v) {
    std::uint32_t u;
    std::memcpy(&u, &v, 4);
    put_u32le(b, u);
}
void put_bytes(Bytes& b, const std::uint8_t* p, std::size_t n) { b.insert(b.end(), p, p + n); }
// P1g: one byte below ff, else ff u32le.
void put_count(Bytes& b, std::uint32_t v) {
    if (v < tess::kLongCount) return put_u8(b, std::uint8_t(v));
    put_u8(b, tess::kLongCount);
    put_u32le(b, v);
}
// ff u32le: the long form, which the corpus writes for every child count and SurfacicReps length.
void put_long(Bytes& b, std::uint32_t v) {
    put_u8(b, tess::kLongCount);
    put_u32le(b, v);
}

std::uint32_t checked(std::size_t v, const char* what) {
    if (v > 0xffffffffu) fail(EncodeErrorCode::Unsupported, std::string("CGR: ") + what + " exceeds 4 GiB (u32 lengths)");
    return std::uint32_t(v);
}

struct Box {
    std::array<float, 3> lo{std::numeric_limits<float>::infinity(), std::numeric_limits<float>::infinity(), std::numeric_limits<float>::infinity()};
    std::array<float, 3> hi{-std::numeric_limits<float>::infinity(), -std::numeric_limits<float>::infinity(), -std::numeric_limits<float>::infinity()};
    bool empty = true;
    void add(std::span<const float> xyz) {
        for (std::size_t i = 0; i + 2 < xyz.size(); i += 3)
            for (int k = 0; k < 3; ++k) {
                lo[k] = std::min(lo[k], xyz[i + std::size_t(k)]);
                hi[k] = std::max(hi[k], xyz[i + std::size_t(k)]);
            }
        empty &= xyz.size() < 3;
    }
    void add(const Box& o) {
        if (o.empty) return;
        for (int k = 0; k < 3; ++k) lo[k] = std::min(lo[k], o.lo[k]), hi[k] = std::max(hi[k], o.hi[k]);
        empty = false;
    }
};

struct Sphere {
    float radius = 0;
    std::array<float, 3> centre{};
};

// A framed node's header sphere (zero without points).
Sphere sphere_of(const Box& b) {
    Sphere s;
    if (b.empty) return s;
    float h[3];
    for (int k = 0; k < 3; ++k) {
        h[k] = (b.hi[k] - b.lo[k]) * 0.5f;
        s.centre[k] = b.lo[k] + h[k];
    }
    const float sum = (h[0] * h[0] + h[1] * h[1]) + h[2] * h[2];
    s.radius = std::sqrt(sum);
    return s;
}

// The sphere holding spheres a and b (a group node's sphere is its children's, merged in order).
Sphere merge(const Sphere& a, const Sphere& b) {
    double d2 = 0;
    for (int k = 0; k < 3; ++k) d2 += (double(b.centre[k]) - a.centre[k]) * (double(b.centre[k]) - a.centre[k]);
    const double d = std::sqrt(d2);
    if (d + b.radius <= a.radius) return a;
    if (d + a.radius <= b.radius) return b;
    const double r = (d + a.radius + b.radius) / 2;
    Sphere s;
    s.radius = float(r);
    for (int k = 0; k < 3; ++k) s.centre[k] = float(a.centre[k] + (double(b.centre[k]) - a.centre[k]) * (r - a.radius) / d);
    return s;
}

// A sphere holding every point (Ritter's construction, the radius then set to the largest distance from the centre,
// rounded up to f32). The corpus spheres are tight in the same sense; the construction CATIA uses was not identified.
std::array<float, 4> enclosing_sphere(std::span<const float> xyz) {
    const std::size_t n = xyz.size() / 3;
    auto p = [&](std::size_t i, int k) { return double(xyz[3 * i + std::size_t(k)]); };
    auto far_from = [&](const double* c) {
        std::size_t best = 0;
        double bd = -1;
        for (std::size_t i = 0; i < n; ++i) {
            double d = 0;
            for (int k = 0; k < 3; ++k) d += (p(i, k) - c[k]) * (p(i, k) - c[k]);
            if (d > bd) bd = d, best = i;
        }
        return best;
    };
    const double x0[3] = {p(0, 0), p(0, 1), p(0, 2)};
    const std::size_t a = far_from(x0);
    const double xa[3] = {p(a, 0), p(a, 1), p(a, 2)};
    const std::size_t b = far_from(xa);
    double c[3], r = 0;
    for (int k = 0; k < 3; ++k) c[k] = (p(a, k) + p(b, k)) / 2, r += (p(a, k) - p(b, k)) * (p(a, k) - p(b, k));
    r = std::sqrt(r) / 2;
    for (std::size_t i = 0; i < n; ++i) {
        double d = 0;
        for (int k = 0; k < 3; ++k) d += (p(i, k) - c[k]) * (p(i, k) - c[k]);
        d = std::sqrt(d);
        if (d <= r) continue;
        const double nr = (r + d) / 2;
        for (int k = 0; k < 3; ++k) c[k] += (p(i, k) - c[k]) * (nr - r) / d;
        r = nr;
    }
    std::array<float, 4> out{float(c[0]), float(c[1]), float(c[2]), 0};
    double far = 0;
    for (std::size_t i = 0; i < n; ++i) {
        double d = 0;
        for (int k = 0; k < 3; ++k) d += (p(i, k) - out[std::size_t(k)]) * (p(i, k) - out[std::size_t(k)]);
        far = std::max(far, d);
    }
    far = std::sqrt(far);
    out[3] = float(far);
    if (double(out[3]) < far) out[3] = std::nextafter(out[3], std::numeric_limits<float>::infinity());
    return out;
}

void put_header(Bytes& b, bool root, const Sphere& s) {
    put_bytes(b, tess::kNodeTag, 4);
    put_bytes(b, std::array<std::uint8_t, 4>{0, 0, 0, 1}.data(), 4);
    put_u8(b, root ? 1 : 0);
    put_f32(b, s.radius);
    put_u32le(b, 0);
    for (float c : s.centre) put_f32(b, c);
    put_u32le(b, 0);
}

void put_token(Bytes& b, std::uint8_t lists) {
    put_bytes(b, tess::kListToken, 2);
    put_u8(b, 0);
    put_u8(b, 0);
    put_u8(b, lists);
}

void put_attribute(Bytes& b, std::uint8_t flags, std::uint8_t kind, Color c) {
    put_u8(b, std::uint8_t(flags | (c.a < 255 ? tess::kTransparent : 0)));
    put_u8(b, kind);
    put_bytes(b, tess::kAttributeTail, 2);
    for (std::uint8_t v : {c.a, c.b, c.g, c.r}) put_u8(b, v);
}

// Triangles as strips (the corpus writes strips only): a triangle continues the open strip when the strip's next
// triangle is exactly it (same corners, same first corner), otherwise it starts a strip of its own.
void put_record(Bytes& b, const std::vector<std::uint32_t>& tris, int width) {
    std::vector<std::uint32_t> lengths, refs;
    refs.reserve(tris.size());
    for (std::size_t t = 0; t + 2 < tris.size(); t += 3) {
        const std::uint32_t x = tris[t], y = tris[t + 1], z = tris[t + 2];
        if (!lengths.empty()) {
            const std::size_t len = lengths.back();
            const std::uint32_t u = refs[refs.size() - 2], v = refs.back();
            const bool even = (len - 2) % 2 == 0;  // the strip's next triangle is (u, v, .) at an even position, else (v, u, .)
            if ((even && x == u && y == v) || (!even && x == v && y == u)) {
                refs.push_back(z);
                ++lengths.back();
                continue;
            }
        }
        lengths.push_back(3);
        refs.insert(refs.end(), {x, y, z});
    }
    put_u8(b, tess::kRecordStart);
    put_u8(b, tess::kRecordMarker | tess::kStrips);
    put_count(b, checked(lengths.size(), "strip count"));
    put_long(b, checked(refs.size(), "reference count"));
    for (std::uint32_t l : lengths) put_count(b, l);
    const std::size_t at = b.size();
    b.resize(at + refs.size() * std::size_t(width));
    std::uint8_t* q = b.data() + at;
    for (std::uint32_t r : refs)
        for (int k = width - 1; k >= 0; --k) *q++ = std::uint8_t(r >> (8 * k));
}

Bytes face_record(std::span<const float> xyz) {
    Bytes r;
    r.reserve(doc::kFaceRecordBytes);
    put_long(r, doc::kFaceRecordBytes);
    r.insert(r.end(), doc::kFaceRecordZeros, 0);
    Box b;
    b.add(xyz);
    for (int k = 0; k < 3; ++k) put_f32(r, (b.lo[k] + b.hi[k]) * 0.5f);
    for (int k = 0; k < 3; ++k) put_f32(r, (b.hi[k] - b.lo[k]) * 0.5f);
    for (float v : enclosing_sphere(xyz)) put_f32(r, v);
    put_u8(r, doc::kFaceRecordEnd);
    return r;
}

Bytes edge_record(std::size_t polylines) {
    Bytes r;
    const std::size_t len = 5 + doc::kEdgeRecordZeros + sizeof doc::kEdgeEntry * polylines;
    put_long(r, checked(len, "SurfacicReps record"));
    r.insert(r.end(), doc::kEdgeRecordZeros, 0);
    for (std::size_t i = 0; i < polylines; ++i) put_bytes(r, doc::kEdgeEntry, sizeof doc::kEdgeEntry);
    return r;
}

void put_points(Bytes& out, std::span<const float> xyz, bool normals) {
    const std::size_t n = xyz.size() / 3;
    put_count(out, checked(n, "point count"));
    put_count(out, normals ? std::uint32_t(n) : 0);
    put_u8(out, 0);     // no texture coordinates
    put_u8(out, 0);
    put_u8(out, 0);
    // The point before the first is 0 0 0 (as the reader starts). Bitwise comparison: a prefix the reader copies must be
    // the same bits (0 and -0 differ).
    const float zero[3] = {0.0f, 0.0f, 0.0f};
    auto same = [&](std::size_t i, int k) { return std::memcmp(&xyz[3 * i + std::size_t(k)], i ? &xyz[3 * (i - 1) + std::size_t(k)] : &zero[k], 4) == 0; };
    std::vector<std::uint8_t> ops(n);
    std::size_t words = 0;
    for (std::size_t i = 0; i < n; ++i) {
        int op = tess::kOpXyz;
        if (same(i, 0)) op = !same(i, 1) ? tess::kOpYz : !same(i, 2) ? tess::kOpZ : tess::kOpRepeat;
        ops[i] = std::uint8_t(op);
        words += std::size_t(tess::kOpWords[op]);
    }
    if (16 * (3 * n - words) < n) {  // the saved words (4 bytes each) do not pay for the table's ceil(n / 4) bytes: raw
        put_u8(out, tess::kPointsRaw);
        for (float v : xyz) put_f32(out, v);
        return;
    }
    put_u8(out, tess::kPointsTable);
    const std::size_t at = out.size();
    out.resize(at + (n + 3) / 4, 0);
    for (std::size_t i = 0; i < n; ++i) out[at + (i >> 2)] |= std::uint8_t(ops[i] << ((i & 3) * 2));
    put_count(out, checked(words, "point words"));
    for (std::size_t i = 0; i < n; ++i)
        for (int k = 3 - tess::kOpWords[ops[i]]; k < 3; ++k) put_f32(out, xyz[3 * i + std::size_t(k)]);
}

// The normal block (formats/catia/tessellation_format.hpp): one code per point, two words for codes below kNormalAxis.
void put_normals(Bytes& out, std::span<const float> normals) {
    const std::size_t n = normals.size() / 3;
    std::vector<tess::NormalCode> codes(n);
    std::size_t words = 0;
    for (std::size_t i = 0; i < n; ++i) {
        codes[i] = tess::encode_normal(&normals[3 * i]);
        words += codes[i].code < tess::kNormalAxis ? 2 : 0;
    }
    put_count(out, checked(words, "normal words"));
    for (const tess::NormalCode& c : codes)
        if (c.code < tess::kNormalAxis)
            for (std::int16_t w : {c.a, c.b}) put_u8(out, std::uint8_t(std::uint16_t(w))), put_u8(out, std::uint8_t(std::uint16_t(w) >> 8));
    const std::size_t at = out.size();
    out.resize(at + (n + 1) / 2, 0);
    for (std::size_t i = 0; i < n; ++i) out[at + i / 2] |= std::uint8_t(codes[i].code << (4 * (i % 2)));
}

struct Node {
    Bytes content;  // from the node tag on
    Bytes record;   // SurfacicReps
    Sphere sphere;
    Box box;
};

Node geometry_node(const Body& body) {
    Node n;
    n.box.add(body.positions);
    n.sphere = sphere_of(n.box);
    const std::size_t points = body.positions.size() / 3;
    const int width = tess::cfv2_reference_bytes(checked(points, "point count"));
    std::size_t refs = 0;
    for (const Face& f : body.faces) refs += f.triangles.size();
    n.content.reserve(64 + 16 * points + refs * std::size_t(width) + 32 * body.faces.size());
    put_header(n.content, false, n.sphere);
    put_token(n.content, tess::kGeometryLists);
    put_points(n.content, body.positions, !body.normals.empty());
    if (!body.normals.empty()) put_normals(n.content, body.normals);
    put_f32(n.content, kSag);
    put_u8(n.content, 0);  // no coarse levels of detail
    put_u8(n.content, 1);  // one group: the faces
    put_u8(n.content, tess::kPerItem);
    put_u8(n.content, tess::kFacetGroup);
    put_count(n.content, checked(body.faces.size(), "face count"));
    for (const Face& f : body.faces) put_record(n.content, f.triangles, width);
    for (const Face& f : body.faces) put_attribute(n.content, std::uint8_t(tess::kFaceBase | (body.solid ? tess::kSolid : 0)), tess::kFaceAttribute, f.color);
    n.record = face_record(body.positions);
    return n;
}

// At most 255 colour runs per node (the group count is a byte).
Node polyline_node(std::span<const EdgeRun> runs) {
    Node n;
    std::size_t lines = 0;
    for (const EdgeRun& r : runs)
        for (auto pl : r.polylines) n.box.add(pl), ++lines;
    n.sphere = sphere_of(n.box);
    put_header(n.content, false, n.sphere);
    put_token(n.content, 0);
    put_f32(n.content, kSag);
    put_u8(n.content, 0);
    put_u8(n.content, std::uint8_t(runs.size()));
    for (const EdgeRun& r : runs) {
        put_u8(n.content, tess::kPerGroup);
        put_u8(n.content, tess::kPolylineGroup);
        put_count(n.content, checked(r.polylines.size(), "polyline count"));
        for (auto pl : r.polylines) {
            put_u8(n.content, tess::kExplicitPolyline);
            put_count(n.content, checked(pl.size() / 3, "polyline length"));
            put_u8(n.content, tess::kExplicitPoints);
            for (float v : pl) put_f32(n.content, v);
        }
        put_attribute(n.content, doc::kEdgeFlags, tess::kFaceAttribute, r.color);
    }
    n.record = edge_record(lines);
    return n;
}

void put_framed(Bytes& out, const Node& n) {
    put_u8(out, doc::kFramedNode);
    put_u8(out, tess::kFrame);
    put_u32le(out, checked(n.content.size() + tess::kFrameBytes, "node"));
    put_bytes(out, doc::kNodeLead, 2);
    out.insert(out.end(), n.content.begin(), n.content.end());
}

void put_group(Bytes& out, bool root, const Sphere& s, std::uint32_t children) {
    put_u8(out, doc::kGroupNode);
    put_bytes(out, doc::kNodeLead, 2);
    put_header(out, root, s);
    put_token(out, 0);
    put_long(out, children);
}

}  // namespace

Tessellation write_tessellation(const std::vector<Body>& bodies, const std::vector<EdgeRun>& edges, unsigned threads) {
    std::vector<Node> nodes;
    for (std::size_t k = 0; k == 0 || k < edges.size(); k += 255)  // a polyline node always comes first, as in the corpus
        nodes.push_back(polyline_node(std::span<const EdgeRun>(edges).subspan(std::min(k, edges.size()), std::min<std::size_t>(255, edges.size() - std::min(k, edges.size())))));
    const std::size_t first = nodes.size();
    nodes.resize(first + bodies.size());
    std::size_t points = 0;
    for (const Body& b : bodies) points += b.positions.size() / 3;
    const std::size_t grain = std::max<std::size_t>(1, bodies.size() / std::max<std::size_t>(1, pieces_for(points, 40, threads)));
    parallel_for(bodies.size(), grain, threads, [&](std::size_t b, std::size_t e) {
        for (std::size_t i = b; i < e; ++i) nodes[first + i] = geometry_node(bodies[i]);
    });

    Tessellation t;
    Sphere group = nodes[0].sphere;
    Box all;
    std::size_t bytes = 128, reps = 0;
    for (std::size_t i = 0; i < nodes.size(); ++i) {
        if (i) group = merge(group, nodes[i].sphere);
        all.add(nodes[i].box);
        bytes += nodes[i].content.size() + 16;
        reps += nodes[i].record.size();
    }
    t.scene_graph.reserve(bytes);
    t.surfacic_reps.reserve(reps);
    put_group(t.scene_graph, true, group, 1);  // the root holds one group, which holds every node
    put_u8(t.scene_graph, doc::kChildLead);
    put_group(t.scene_graph, false, group, checked(nodes.size(), "node count"));
    for (Node& n : nodes) {
        put_u8(t.scene_graph, doc::kChildLead);
        put_framed(t.scene_graph, n);
        put_count(t.scene_graph, checked(t.surfacic_reps.size(), "SurfacicReps"));
        t.surfacic_reps.insert(t.surfacic_reps.end(), n.record.begin(), n.record.end());
        n = Node{};
    }
    checked(t.scene_graph.size(), "tessellation");
    checked(t.surfacic_reps.size(), "SurfacicReps");
    if (!all.empty)
        for (int k = 0; k < 3; ++k) t.box[std::size_t(k)] = all.lo[k], t.box[std::size_t(k) + 3] = all.hi[k];
    return t;
}

}  // namespace cadcore::enc::cgr_file
