#include "encode/cgr_scene.hpp"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <limits>

#include "core/parallel.hpp"
#include "encode/common.hpp"
#include "formats/catia/cgr_document.hpp"
#include "formats/catia/tessellation_format.hpp"
#include "formats/catia/uvr_document.hpp"

namespace cadcore::enc::cgr_file {
namespace {

namespace tess = formats::catia::tess;
namespace doc = formats::catia::cgr;
namespace uvr = formats::catia::uvr;
using formats::catia::Generation;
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

// The CFV3 bit stream (formats/catia/tessellation_format.hpp cfv3_field_bits): the word being filled and its free bits.
struct Bits {
    std::size_t word = 0;
    int left = 0;
};

// How a node's lists are written: the generation, and the stream-wide bit stream of CFV3 (whose refill words go where the
// stream stands, so CFV3 nodes are written into the stream in order).
struct Lists {
    Generation g;
    Bits* bits;
    bool v3() const { return g == Generation::Cfv3; }
    // The fields of a node of `count` points: CFV2 bytes per reference, CFV3 bits per length and reference.
    int width(std::uint32_t count) const { return v3() ? tess::cfv3_field_bits(count) : tess::cfv2_reference_bytes(count); }
    void put_bits(Bytes& out, std::uint32_t v, int n) const {
        for (int k = 0; k < n;) {
            if (bits->left == 0) {
                bits->word = out.size();
                out.resize(out.size() + 4, 0);
                bits->left = 32;
            }
            const int take = std::min(n - k, bits->left), at = 32 - bits->left;
            const std::uint32_t chunk = take == 32 ? v : (v >> k) & ((1u << take) - 1);
            std::uint8_t* w = out.data() + bits->word;
            const std::uint32_t merged = (std::uint32_t(w[0]) | std::uint32_t(w[1]) << 8 | std::uint32_t(w[2]) << 16 | std::uint32_t(w[3]) << 24) | chunk << at;
            for (int q = 0; q < 4; ++q) w[q] = std::uint8_t(merged >> (8 * q));
            bits->left -= take;
            k += take;
        }
    }
};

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

void put_header(Bytes& b, bool root, const Sphere& s, float field = 0.0f, std::uint32_t id = 0) {
    put_bytes(b, tess::kNodeTag, 4);
    put_bytes(b, std::array<std::uint8_t, 4>{0, 0, 0, 1}.data(), 4);
    put_u8(b, root ? 1 : 0);
    put_f32(b, s.radius);
    put_f32(b, field);
    for (float c : s.centre) put_f32(b, c);
    put_u32le(b, id);
}

// The list token: its third byte is 0 in a CGR, 2 in a 3DXML representation.
void put_token(Bytes& b, std::uint8_t lists, const Lists& l) {
    put_bytes(b, tess::kListToken, 2);
    put_u8(b, l.v3() ? 2 : 0);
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
// triangle is exactly it (same corners, same first corner) and the strip's length still fits its field, otherwise it
// starts a strip of its own.
void put_record(Bytes& b, const std::vector<std::uint32_t>& tris, int width, const Lists& l) {
    const std::uint32_t longest = !l.v3() || width >= 32 ? 0xffffffffu : (1u << width) - 1;
    std::vector<std::uint32_t> lengths, refs;
    refs.reserve(tris.size());
    for (std::size_t t = 0; t + 2 < tris.size(); t += 3) {
        const std::uint32_t x = tris[t], y = tris[t + 1], z = tris[t + 2];
        if (!lengths.empty() && lengths.back() < longest) {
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
    if (l.v3()) {
        for (std::uint32_t n : lengths) l.put_bits(b, n, width);
        for (std::uint32_t r : refs) l.put_bits(b, r, width);
        return;
    }
    for (std::uint32_t n : lengths) put_count(b, n);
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

void put_points(Bytes& out, std::span<const float> xyz, bool normals, const Lists& l) {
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
    const bool raw = 16 * (3 * n - words) < n;  // the saved words (4 bytes each) do not pay for the table's ceil(n / 4) bytes
    const std::uint8_t encoding = raw ? tess::kPointsRaw : tess::kPointsTable;
    if (l.v3()) l.put_bits(out, encoding, 1);
    else put_u8(out, encoding);
    if (raw) {
        for (float v : xyz) put_f32(out, v);
        return;
    }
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
    Bytes content;  // from the node tag on (CFV2)
    Bytes record;   // SurfacicReps (CFV2)
    Sphere sphere;
    Box box;
};

std::uint8_t lead_of(const Body& b) { return b.solid ? uvr::kLeadSolid : uvr::kLeadSurface; }

// A geometry node from its tag on, appended to `out`.
void put_geometry(Bytes& out, const Body& body, const Sphere& sphere, const Lists& l) {
    const std::size_t points = body.positions.size() / 3;
    const int width = l.width(checked(points, "point count"));
    put_header(out, false, sphere);
    put_token(out, tess::kGeometryLists, l);
    put_points(out, body.positions, !body.normals.empty(), l);
    if (!body.normals.empty()) put_normals(out, body.normals);
    put_f32(out, kSag);
    put_u8(out, 0);  // no coarse levels of detail
    put_u8(out, 1);  // one group: the faces
    put_u8(out, tess::kPerItem);
    put_u8(out, tess::kFacetGroup);
    put_count(out, checked(body.faces.size(), "face count"));
    for (const Face& f : body.faces) put_record(out, f.triangles, width, l);
    for (const Face& f : body.faces) put_attribute(out, std::uint8_t(tess::kFaceBase | (body.solid ? tess::kSolid : 0)), tess::kFaceAttribute, f.color);
}

// A polyline node from its tag on (at most 255 colour runs: the group count is a byte), appended to `out`.
void put_polylines(Bytes& out, std::span<const EdgeRun> runs, const Sphere& sphere, const Lists& l) {
    put_header(out, false, sphere);
    put_token(out, 0, l);
    put_f32(out, kSag);
    put_u8(out, 0);
    put_u8(out, std::uint8_t(runs.size()));
    for (const EdgeRun& r : runs) {
        put_u8(out, tess::kPerGroup);
        put_u8(out, tess::kPolylineGroup);
        put_count(out, checked(r.polylines.size(), "polyline count"));
        for (auto pl : r.polylines) {
            put_u8(out, tess::kExplicitPolyline);
            put_count(out, checked(pl.size() / 3, "polyline length"));
            put_u8(out, tess::kExplicitPoints);
            for (float v : pl) put_f32(out, v);
        }
        if (l.v3()) put_attribute(out, uvr::kEdgeFlags, tess::kEdgeAttribute, r.color);
        else put_attribute(out, doc::kEdgeFlags, tess::kFaceAttribute, r.color);
    }
}

Box box_of(std::span<const EdgeRun> runs, std::size_t& lines) {
    Box b;
    lines = 0;
    for (const EdgeRun& r : runs)
        for (auto pl : r.polylines) b.add(pl), ++lines;
    return b;
}

Node geometry_node(const Body& body) {
    Node n;
    n.box.add(body.positions);
    n.sphere = sphere_of(n.box);
    std::size_t refs = 0;
    for (const Face& f : body.faces) refs += f.triangles.size();
    n.content.reserve(64 + 16 * body.positions.size() / 3 + refs * 4 + 32 * body.faces.size());
    Bits none;
    put_geometry(n.content, body, n.sphere, Lists{Generation::Cfv2, &none});
    n.record = face_record(body.positions);
    return n;
}

Node polyline_node(std::span<const EdgeRun> runs) {
    Node n;
    std::size_t lines;
    n.box = box_of(runs, lines);
    n.sphere = sphere_of(n.box);
    Bits none;
    put_polylines(n.content, runs, n.sphere, Lists{Generation::Cfv2, &none});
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
    put_token(out, 0, Lists{Generation::Cfv2, nullptr});
    put_long(out, children);
}

// The polyline runs of each polyline node: at least one node (as in the corpus CGRs), 255 runs each.
std::vector<std::span<const EdgeRun>> polyline_nodes(const std::vector<EdgeRun>& edges, bool at_least_one) {
    std::vector<std::span<const EdgeRun>> out;
    for (std::size_t k = 0; (at_least_one && k == 0) || k < edges.size(); k += 255)
        out.push_back(std::span<const EdgeRun>(edges).subspan(std::min(k, edges.size()), std::min<std::size_t>(255, edges.size() - std::min(k, edges.size()))));
    return out;
}

Tessellation cfv2(const std::vector<Body>& bodies, const std::vector<EdgeRun>& edges, unsigned threads) {
    std::vector<Node> nodes;
    for (auto runs : polyline_nodes(edges, true)) nodes.push_back(polyline_node(runs));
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

// CFV3 (formats/catia/uvr_document.hpp): the root frame over one group per node, each group over its framed node.
Tessellation cfv3(const std::vector<Body>& bodies, const std::vector<EdgeRun>& edges) {
    const std::vector<std::span<const EdgeRun>> lines = polyline_nodes(edges, false);
    const std::size_t count = lines.size() + bodies.size();
    std::vector<Sphere> spheres(count);
    Box all;
    std::size_t bytes = 64;
    for (std::size_t i = 0; i < count; ++i) {
        Box b;
        if (i < lines.size()) {
            std::size_t n;
            b = box_of(lines[i], n);
        } else {
            b.add(bodies[i - lines.size()].positions);
            bytes += bodies[i - lines.size()].positions.size() * 4;
        }
        spheres[i] = sphere_of(b);
        all.add(b);
    }
    Sphere root = count ? spheres[0] : Sphere{};
    for (std::size_t i = 1; i < count; ++i) root = merge(root, spheres[i]);

    Tessellation t;
    Bytes& out = t.scene_graph;
    out.reserve(bytes + 96 * count);
    Bits bits;
    const Lists l{Generation::Cfv3, &bits};
    put_u8(out, uvr::kRootFrame);
    put_u8(out, tess::kFrame);
    put_u32le(out, 0);  // the root frame's length, below
    put_bytes(out, uvr::kRootLead, 2);
    put_header(out, false, root, uvr::kRootField, uvr::kRootId);
    put_bytes(out, uvr::kGroupToken, sizeof uvr::kGroupToken);
    put_long(out, checked(count, "node count"));
    for (std::size_t i = 0; i < count; ++i) {
        const bool polylines = i < lines.size();
        const std::uint8_t lead = polylines ? uvr::kLeadSurface : lead_of(bodies[i - lines.size()]);
        put_u8(out, doc::kChildLead);
        put_u8(out, doc::kGroupNode);
        put_bytes(out, std::array<std::uint8_t, 2>{0, lead}.data(), 2);
        put_header(out, false, spheres[i]);
        put_bytes(out, uvr::kGroupToken, sizeof uvr::kGroupToken);
        put_long(out, 1);
        put_u8(out, doc::kChildLead);
        put_u8(out, doc::kFramedNode);
        const std::size_t frame = out.size();
        put_u8(out, tess::kFrame);
        put_u32le(out, 0);
        put_bytes(out, std::array<std::uint8_t, 2>{0, lead}.data(), 2);
        if (polylines) put_polylines(out, lines[i], spheres[i], l);
        else put_geometry(out, bodies[i - lines.size()], spheres[i], l);
        const std::uint32_t length = checked(out.size() - frame, "node");
        for (int k = 0; k < 4; ++k) out[frame + 1 + std::size_t(k)] = std::uint8_t(length >> (8 * k));
        put_count(out, 0);  // its SurfacicReps record: none
    }
    put_bytes(out, uvr::kTail, sizeof uvr::kTail);
    const std::uint32_t root_length = checked(out.size() - 2, "tessellation");
    for (int k = 0; k < 4; ++k) out[2 + std::size_t(k)] = std::uint8_t(root_length >> (8 * k));
    if (!all.empty)
        for (int k = 0; k < 3; ++k) t.box[std::size_t(k)] = all.lo[k], t.box[std::size_t(k) + 3] = all.hi[k];
    return t;
}

}  // namespace

Tessellation write_tessellation(const std::vector<Body>& bodies, const std::vector<EdgeRun>& edges, unsigned threads, Generation generation) {
    return generation == Generation::Cfv3 ? cfv3(bodies, edges) : cfv2(bodies, edges, threads);
}

}  // namespace cadcore::enc::cgr_file
