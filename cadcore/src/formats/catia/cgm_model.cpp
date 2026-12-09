#include "formats/catia/cgm_model.hpp"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <map>
#include <optional>

#include "cadcore/error.hpp"
#include "formats/catia/cgm_compact.hpp"
#include "formats/catia/cgm_tables.hpp"

namespace cadcore::formats::catia::cgm {
namespace {

[[noreturn]] void bad(const std::string& what, std::size_t at) { fail(ErrorCode::Malformed, "CGM record: " + what, at); }

struct Obj {
    std::uint16_t type = 0;
    bool failed = false;   // compact record whose body did not decode (errors_: raised when the object is used)
    bool warned = false;   // decoded with a part left undecoded (warnings_: reported once per surface in Ir::warnings)
    Refs refs;
    ByteView p;  // payload after the reference list
    std::size_t at = 0;
};

// Sequential reader over a payload in the stream's byte order.
struct Rd {
    ByteView b;
    bool big;
    std::size_t k = 0, at = 0;
    bool fixed = false;  // counts are u32 (fixed dialect)
    void need(std::size_t n) const { if (k + n > b.size) fail(ErrorCode::Truncated, "CGM payload ends early", at + k); }
    double f64() {
        need(8);
        std::uint8_t t[8];
        for (int i = 0; i < 8; ++i) t[i] = b[k + (big ? 7 - i : i)];
        double d;
        std::memcpy(&d, t, 8);
        k += 8;
        return d;
    }
    std::int32_t i32() { need(4); auto v = std::int32_t(load_u32(b.data + k, big)); k += 4; return v; }
    std::int16_t i16() { need(2); auto v = std::int16_t(load_u16(b.data + k, big)); k += 2; return v; }
    std::uint8_t u8() { need(1); return b[k++]; }
    std::uint32_t var() { return fixed ? std::uint32_t(i32()) : varint(b, k); }
    // A count: a varint, or a raw u32 in streams of the oldest releases (low byte < 0x80, then 00 00 00).
    std::uint32_t count() {
        if (fixed || (k + 4 <= b.size && b[k + 1] == 0 && b[k + 2] == 0 && b[big ? 0 : 3] == 0 && b[big ? 3 : 0] < 0x80)) return std::uint32_t(i32());
        return var();
    }
    std::size_t left() const { return b.size - k; }
};

struct KnotVector {
    int degree = 0, first = 0, before = 0;  // before: the knots before parameter 0 (segment numbers count from there)
    std::vector<double> knots;
    std::vector<int> mults;
    std::size_t poles() const { std::size_t n = 0; for (int m : mults) n += std::size_t(m); return n - std::size_t(degree) - 1; }
    std::vector<double> expanded() const {
        std::vector<double> k;
        for (std::size_t i = 0; i < knots.size(); ++i) k.insert(k.end(), std::size_t(mults[i]), knots[i]);
        return k;
    }
};

KnotVector knot_vector(Rd& r) {
    KnotVector kv;
    kv.degree = r.i32();
    r.i32();
    kv.first = r.i32();
    const int n = r.i32();
    kv.before = r.i32();
    if (n < 2 || n > 100000) bad("knot count out of range", r.at + r.k);
    for (int i = 0; i < n; ++i) kv.knots.push_back(r.f64());
    for (int i = 0; i < n; ++i) kv.mults.push_back(r.i32());
    return kv;
}

// B-spline after its knot vector -> degree nk knots[nk] (expanded) np rational poles[np][dim] [weights].
void bspline(Rd& r, const KnotVector& kv, int dim, bool rational, std::vector<double>& p) {
    const std::size_t np = kv.poles();
    const auto knots = kv.expanded();
    p.push_back(double(kv.degree));
    p.push_back(double(knots.size()));
    p.insert(p.end(), knots.begin(), knots.end());
    p.push_back(double(np));
    p.push_back(rational ? 1.0 : 0.0);
    for (std::size_t i = 0; i < std::size_t(dim) * np; ++i) p.push_back(r.f64());
    if (rational) for (std::size_t i = 0; i < np; ++i) p.push_back(r.f64());
}

// 216 / 243: i32 n, knot vector (degree 5, n knots), m values per section with two derivatives, box
// -> n knots[n] values[3 n m] box[4].
void sections(Rd& r, int m, std::size_t at, std::vector<double>& p) {
    const std::int32_t n = r.i32();
    const KnotVector kv = knot_vector(r);
    if (kv.degree != 5 || kv.knots.size() != std::size_t(n)) bad("section knot vector", at);
    p.push_back(double(n));
    p.insert(p.end(), kv.knots.begin(), kv.knots.end());
    for (std::size_t i = 0; i < 3 * std::size_t(m) * std::size_t(n) + 4; ++i) p.push_back(r.f64());
}

class Decoder {
public:
    Decoder(const Stream& s, std::vector<std::vector<std::uint32_t>> visible, const CompactLayout* layout, const DecodeOptions& opt) : s_(s), visible_(std::move(visible)), opt_(opt) {
        objs_.resize(s.records.size());
        index_.reserve(s.records.size());
        for (std::size_t i = 0; i < s.records.size(); ++i) {
            objs_[i].type = s.records[i].type;
            objs_[i].at = s.records[i].offset;
            index_.emplace(s.records[i].id, std::uint32_t(i));
        }
        if (layout) {
            // compact bodies in canonical (varint-dialect) form
            canonical_records(s, *layout, [&](std::size_t i, const Canonical& c, const std::string& error) {
                Obj& o = objs_[i];
                if (!error.empty()) {
                    o.failed = true;
                    errors_[std::uint32_t(i)] = error;
                    return;
                }
                o.refs = {refs_.copy(c.refs.data(), c.refs.size()), std::uint32_t(c.refs.size())};
                o.p = ByteView(bytes_.copy(c.payload.data(), c.payload.size()), c.payload.size());
                o.warned = !c.warning.empty();
                if (o.warned) warnings_[std::uint32_t(i)] = c.warning;
            });
            return;
        }
        std::vector<std::uint32_t> refs;
        for (std::size_t i = 0; i < s.records.size(); ++i) {
            Rd r{s.records[i].body, s.big, 0, s.records[i].offset, s.dialect == Dialect::Fixed};
            const std::uint32_t n = r.var();
            if (n > r.left()) bad("reference count", objs_[i].at);
            refs.clear();
            for (std::uint32_t j = 0; j < n; ++j) refs.push_back(r.var());
            objs_[i].refs = {refs_.copy(refs.data(), refs.size()), n};
            objs_[i].p = ByteView(r.b.data + r.k, r.left());
        }
    }

    Ir run() {
        // shells of volumes (525 -> 513 -> 520) bound solids; other shells are sheets
        for (const Record& rec : s_.records)
            if (rec.type == 513 && usable(rec.id))
                for (std::uint32_t r : obj(rec.id).refs) solid_.emplace(r, true);
        for (const Record& rec : s_.records)
            if (rec.type == 520) shell(rec.id);
        // bodies: 500 -> 520 (sheets), 500 -> 525 -> 513 -> 520 (solids); versions of a body share
        // their unchanged shells, so a shell can belong to several bodies
        for (const Record& rec : s_.records) {
            if (rec.type != 500 || !usable(rec.id)) continue;
            Ir::Body bd;
            bd.id = rec.id;
            std::vector<std::uint32_t> todo(obj(rec.id).refs.begin(), obj(rec.id).refs.end());
            for (std::size_t i = 0; i < todo.size() && i < 100000; ++i) {
                if (!usable(todo[i])) continue;
                const Obj& o = obj(todo[i]);
                if (o.type == 525 || o.type == 513) todo.insert(todo.end(), o.refs.begin(), o.refs.end());
                if (o.type == 520)
                    if (auto it = shell_.find(todo[i]); it != shell_.end() && std::find(bd.shells.begin(), bd.shells.end(), it->second) == bd.shells.end()) bd.shells.push_back(it->second);
            }
            if (std::find(s_.roots.begin(), s_.roots.end(), rec.id) != s_.roots.end()) bd.flags |= 1;
            for (std::size_t j = 0; j < visible_.size() && j < 30; ++j)
                if (std::find(visible_[j].begin(), visible_[j].end(), rec.id) != visible_[j].end()) bd.flags |= 2u << j;
            out_.bodies.push_back(std::move(bd));
        }
        out_.vertices.resize(vertex_.size());
        return std::move(out_);
    }

private:
    const Stream& s_;
    // edge-curve tables (map 5) of the releases before CXR5 (CGA-V2, CGM-CXR4) list (parameter, image) pairs
    const bool pair_tables_ = s_.version.compare(0, 6, "CGA-V2") == 0 || s_.version.compare(0, 8, "CGM-CXR4") == 0;
    std::vector<std::vector<std::uint32_t>> visible_;
    DecodeOptions opt_;
    std::vector<Obj> objs_;                // by record number
    FlatMap<std::uint32_t> index_;         // id -> record number
    FlatMap<std::string> errors_, warnings_;  // by record number
    Arena<std::uint32_t> refs_;
    Arena<std::uint8_t> bytes_;            // canonical payloads of compact records
    FlatMap<std::uint32_t> surface_, pcurve_, edge_, vertex_, shell_;
    std::map<std::uint32_t, std::array<double, 2>> box_shift_;  // NURBS surface (IR index): knot start - box start, per parameter
    FlatMap<std::optional<std::uint32_t>> face_;
    FlatMap<bool> solid_;
    Ir out_;

    const Obj& obj(std::uint32_t id) const {
        const auto it = index_.find(id);
        if (it == index_.end()) bad("reference to a missing object " + std::to_string(id), 0);
        const Obj& o = objs_[it->second];
        if (o.failed) throw DecodeError(ErrorCode::Unsupported, errors_.at(it->second), o.at);
        return o;
    }
    Rd rd(const Obj& o) const { return Rd{o.p, s_.big, 0, o.at, s_.dialect == Dialect::Fixed}; }
    bool usable(std::uint32_t id) const { const auto it = index_.find(id); return it != index_.end() && !objs_[it->second].failed; }
    static std::uint32_t first(const Obj& o) {
        if (o.refs.empty()) bad("record without its first reference", o.at);
        return o.refs[0];
    }

    // One item of a 155 expression (varint form: i16 code, [i16 inputs, i16 0 for codes 1 and 4], f64
    // values, child items) -> code nvals vals nkids kids (cgm_model.hpp PcExpr).
    static void expr(Rd& r, std::vector<double>& p, int depth, bool linear) {
        if (depth > 32) bad("expression too deep", r.at + r.k);
        const int code = r.i16();
        int vals = 0, kids = 0;
        switch (code) {
            case 1: case 4: {
                const int n = r.i16();
                r.i16();
                if (n < 1 || n > 8) bad("expression input count", r.at + r.k);
                vals = 3;
                kids = code == 4 ? n : 0;
                break;
            }
            case 2: vals = 4; break;
            case 3: kids = 2; break;
            case 7: vals = 5; break;
            default: throw DecodeError(ErrorCode::Unsupported, "expression item code " + std::to_string(code), r.at + r.k);
        }
        p.push_back(code);
        p.push_back(vals);
        for (int i = 0; i < vals; ++i) p.push_back(linear && code == 1 && i == 2 ? 0.0 : r.f64());
        p.push_back(kids);
        for (int i = 0; i < kids; ++i) expr(r, p, depth + 1, linear);
    }

    // The curve an edge curve stands for: its first one (edge curves nest).
    std::uint32_t curve_of(std::uint32_t c) const {
        for (int depth = 0; is_edge_curve(obj(c).type); ++depth) {
            if (depth > 8) bad("edge curves nest too deep", obj(c).at);
            c = first(obj(c));
        }
        return c;
    }

    // A 3D quintic Hermite curve (120: knot vector, i16 n, P D1 [3][n], i16 has2, D2[3][n], t0 t1) as the same curve in B-spline
    // form: one Bezier arc per interval, sharing their end points (interior knots of multiplicity 5).
    static void hermite3(Rd& r, std::size_t at, std::vector<double>& p) {
        const KnotVector kv = knot_vector(r);
        const auto n = std::size_t(r.i16());
        if (kv.degree != 5 || n != kv.knots.size()) bad("3D Hermite knot vector", at);
        std::vector<double> v[3];
        for (int d = 0; d < 3; ++d) {
            if (d == 2 && r.i16() == 0) throw DecodeError(ErrorCode::Unsupported, "3D Hermite curve without second derivatives not decoded", at);
            for (std::size_t i = 0; i < 3 * n; ++i) v[d].push_back(r.f64());
        }
        r.k += 16;
        if (r.left() != 0) bad("3D Hermite payload length", at);
        const auto point = [&](std::size_t i, double h, double h1, double h2) {
            for (std::size_t c = 0; c < 3; ++c) p.push_back(h * v[0][c * n + i] + h1 * v[1][c * n + i] + h2 * v[2][c * n + i]);
        };
        p.push_back(5);
        p.push_back(double(5 * n + 2));
        for (std::size_t i = 0; i < n; ++i)
            for (int m = 0; m < (i == 0 || i + 1 == n ? 6 : 5); ++m) p.push_back(kv.knots[i]);
        p.push_back(double(5 * n - 4));
        p.push_back(0);
        point(0, 1, 0, 0);
        for (std::size_t i = 0; i + 1 < n; ++i) {
            const double h = kv.knots[i + 1] - kv.knots[i];
            point(i, 1, h / 5, 0);
            point(i, 1, 2 * h / 5, h * h / 20);
            point(i + 1, 1, -2 * h / 5, h * h / 20);
            point(i + 1, 1, -h / 5, 0);
            point(i + 1, 1, 0, 0);
        }
    }

    // A revolution's profile (cgm_model.hpp SurfRevolution): edge curves stand for their first curve.
    void profile(std::uint32_t c, std::vector<double>& p) {
        c = curve_of(c);
        const Obj& o = obj(c);
        Rd r = rd(o);
        switch (o.type) {
            case 150: case 151: case 152: case 160: case 170:
                p.push_back(1);
                p.push_back(double(pcurve(c)));
                return;
            case 101: case 102:
                p.push_back(1);
                p.push_back(double(conic(c)));
                return;
            case 100:
                p.push_back(2);
                for (int i = 0; i < 6; ++i) p.push_back(r.f64());
                return;
            case 120:
                p.push_back(3);
                hermite3(r, o.at, p);
                return;
            case 130: {
                const KnotVector kv = knot_vector(r);
                const bool rat = r.i16() != 0;
                p.push_back(3);
                bspline(r, kv, 3, rat, p);
                return;
            }
            default: throw DecodeError(ErrorCode::Unsupported, "revolution profile of class " + std::to_string(o.type), o.at);
        }
    }

    void warn(const std::string& why, std::uint32_t id) {
        for (auto& w : out_.warnings)
            if (w.why == why) { ++w.count; return; }
        out_.warnings.push_back({why, 1, id});
    }

    std::uint32_t surface(std::uint32_t id) {
        if (auto it = surface_.find(id); it != surface_.end()) return it->second;
        const Obj& o = obj(id);
        if (o.type == 212 || o.type == 241 || o.type == 242 || o.type == 244) {
            const std::uint32_t r = surface(first(o));
            surface_[id] = r;
            return r;
        }
        Ir::Surface sf;
        sf.id = id;
        Rd r = rd(o);
        auto vec = [&](int n) { for (int i = 0; i < n; ++i) sf.p.push_back(r.f64()); };
        switch (o.type) {
            case 200: {
                sf.kind = SurfPlane;
                if (o.p.size == 120) {
                    vec(9);
                } else if (o.p.size % 8 == 1) {
                    vec(3);
                    const std::uint8_t mask = r.u8();
                    for (int j = 0; j < 6; ++j) sf.p.push_back(mask >> j & 1 ? 0.0 : r.f64());
                } else {
                    bad("plane payload length", o.at);
                }
                break;
            }
            case 201: {
                if (o.p.size / 8 < 15) bad("cylinder payload length", o.at);
                sf.kind = SurfCylinder;
                vec(9);
                const double rad = r.f64();
                r.k += 4 * 8;
                // u is the arc length divided by the stored scale s: s = 1 on every cylinder but the carriers of offsets,
                // whose s is r / (the base's r), so that their u is the base's
                const double s = r.f64();
                sf.p.push_back(rad);
                sf.p.push_back(rad / s);
                break;
            }
            case 202: {
                if (o.p.size != 184) bad("cone payload length", o.at);
                sf.kind = SurfCone;
                vec(14);          // o X Y Z, half-angle, radius at v = 0
                r.k += 4 * 8;     // u0 u1 v0 v1
                sf.p.push_back(r.f64());  // su
                // v scale (1 in every record) and v offset: the point at v is the cone's point at v - offset (the offset is
                // 0 but on the carriers of offsets, whose v is the base's); the IR's v is the stored v
                if (r.f64() != 1) bad("cone v scale other than 1", o.at);
                const double off = r.f64(), ca = std::cos(sf.p[12]), sa = std::sin(sf.p[12]);
                for (std::size_t c = 0; c < 3; ++c) sf.p[c] -= off * sa * sf.p[9 + c];
                sf.p[13] -= off * ca;
                break;
            }
            case 210: {
                // profile: a p-curve, or an edge curve whose first curve is one (same parameter)
                std::uint32_t prof = first(o);
                prof = curve_of(prof);
                const std::uint16_t t = obj(prof).type;
                if (t == 100 || t == 120 || t == 130) {
                    // a 3D curve profile (the revolution's profile forms 2, 3)
                    sf.kind = SurfExtrusionCurve;
                    vec(3);
                    if (extrusion_offset(o) != 0) throw DecodeError(ErrorCode::Unsupported, "extrusion of a 3D curve with a parameter offset not decoded", o.at);
                    profile(first(o), sf.p);
                    break;
                }
                std::uint32_t pi = t == 101 || t == 102 ? conic(prof) : pcurve(prof);
                if (const double off = extrusion_offset(o); off != 0) pi = moved(pi, off);
                const double pc = double(pi);
                sf.kind = SurfExtrusion;
                sf.p.push_back(pc);
                vec(3);
                break;
            }
            case 214: {
                // carrier, base; d, the carrier's class (0 none, 1 cylinder, 2 sphere, 3 torus, 4 cone, 5 plane, 6 fillet,
                // 8 extrusion), box. The surface is the carrier, in its own parameters; without one, the base offset by d
                // along its normal. A carrier is that offset in the base's parameters, but a plane may turn its frame
                if (o.refs.size() != 2 || o.p.size != 42) bad("offset surface layout", o.at);
                const double d = r.f64();
                if (const int cls = r.i16(); cls != 0) {
                    // the class names the carrier record's type (checked on every corpus offset)
                    static constexpr std::uint16_t kCarrier[9] = {0, 201, 203, 204, 202, 200, 216, 0, 210};
                    if (cls < 0 || cls > 8 || kCarrier[cls] == 0) bad("offset carrier class " + std::to_string(cls), o.at);
                    if (usable(o.refs[0]) && obj(o.refs[0]).type != kCarrier[cls])
                        bad("offset carrier class " + std::to_string(cls) + " on a record of type " + std::to_string(obj(o.refs[0]).type), o.at);
                    try {
                        const std::uint32_t c = surface(o.refs[0]);
                        surface_[id] = c;
                        return c;
                    } catch (const DecodeError& e) {
                        warn("offset surface written as the offset of its base: its carrier is not decoded (" + std::string(e.what()) + ")", id);
                    }
                }
                sf.kind = SurfOffset;
                sf.p = {double(surface(o.refs[1])), d};
                break;
            }
            case 246: {
                // plane bent about an axis normal to it: (u, v) are the bent plane's, the point is the unbent one (FINDINGS.md).
                // Payload: box, 4 ints, pi, 2 ints, R, pi, int, frame A (X Y Z o), int, frame B, box, 4 ints (328 bytes)
                if (o.p.size != 328) bad("bent plane payload length", o.at);
                const double base = double(surface(first(o)));
                r.k = 64;
                const double radius = r.f64();
                if (!(std::isfinite(radius) && radius != 0)) bad("bent plane radius", o.at);
                sf.kind = SurfBent;
                sf.p = {base};
                r.k = 84;
                vec(12);
                r.k = 184;
                vec(12);
                sf.p.push_back(radius);
                break;
            }
            case 245: {
                const double base = double(surface(first(o)));
                r.k += 4 * 8 + 4 * 4;  // the base's box, 4 ints
                sf.kind = SurfAffine;
                sf.p = {base};
                vec(12);
                break;
            }
            case 203:
                // o A B C r, box, k: u / k and v / k are the angles. k = r but on the carriers of offsets, whose k is the
                // base's r, so that their parameters are the base's
                if (o.p.size / 8 < 18) bad("sphere payload length", o.at);
                sf.kind = SurfSphere;
                vec(12);
                r.k += 5 * 8;
                sf.p.push_back(r.f64());
                break;
            case 204: {
                // o X Y Z R r, two boxes, su sv: u / su and v / sv are the angles. su sv = R r but on the carriers of offsets
                // (the base's R r): the IR's torus then has the scales (16 values)
                if (o.p.size / 8 < 24) bad("torus payload length", o.at);
                sf.kind = SurfTorus;
                vec(14);
                r.k += 8 * 8;
                const double su = r.f64(), sv = r.f64();
                if (su != sf.p[12] || sv != sf.p[13]) { sf.p.push_back(su); sf.p.push_back(sv); }
                break;
            }
            case 211: {
                sf.kind = SurfRevolution;
                vec(12);
                r.k += 4 * 8 + 8;  // box, two ints
                sf.p.push_back(r.f64());  // k
                profile(first(o), sf.p);
                break;
            }
            case 216:
                sf.kind = SurfFillet;
                sections(r, 10, o.at, sf.p);
                // The 31-byte tail of varint and 2011 streams (f64 rho, i32, f64, f64, 3 bytes) starts with the v scale: the
                // arc angle is th v / rho from v = 0 (contact point 1) to v = rho (contact point 2); the box is the face's
                // extent. The IR's (v0, v1) are the scale's ends, (0, rho). Other tails (2012+) have no such field.
                if (r.left() == 31) {
                    const double rho = r.f64();
                    if (!(std::isfinite(rho) && rho > 0)) bad("fillet v scale", o.at);
                    sf.p[sf.p.size() - 2] = 0;
                    sf.p.back() = rho;
                }
                break;
            case 243: case 251: {
                // 251: its 243's surface and parameters (its other reference, a guide p-curve, is not needed)
                const Obj& f = o.type == 251 ? obj(first(o)) : o;
                const bool affine = f.type == 245;  // an affine copy of the sections: the same surface as that of the moved sections
                const Obj& g = affine ? obj(first(f)) : f;
                if (g.type != 243) bad("ruled surface without its two-curve section record", o.at);
                Rd q = rd(g);
                sf.kind = SurfRuled;
                sections(q, 6, g.at, sf.p);
                if (q.left() >= 16) {  // the values of v at A and at B (the IR's are 0 and 1)
                    const double wa = q.f64(), wb = q.f64();
                    if (!(std::isfinite(wa * wb) && wa != wb)) bad("ruled surface parameters of its two curves", g.at);
                    const std::size_t n = std::size_t(sf.p[0]);
                    for (std::size_t i = 0; i < 3 * n; ++i) {
                        double* v = sf.p.data() + 1 + n + 6 * i;
                        for (int c = 0; c < 3; ++c) {
                            const double d = (v[c + 3] - v[c]) / (wb - wa);
                            v[c] -= wa * d;
                            v[c + 3] = v[c] + d;
                        }
                    }
                }
                if (affine) {
                    Rd a = rd(f);
                    a.k += 4 * 8 + 4 * 4;
                    double m[12];
                    for (double& x : m) x = a.f64();
                    const std::size_t n = std::size_t(sf.p[0]);
                    for (std::size_t i = 0; i < 6 * n; ++i) {  // S, S', S'': n x (A, B) each
                        double* v = sf.p.data() + 1 + n + 3 * i;
                        const double w[3] = {v[0], v[1], v[2]};
                        for (int c = 0; c < 3; ++c) v[c] = m[3 * c] * w[0] + m[3 * c + 1] * w[1] + m[3 * c + 2] * w[2] + (i < 2 * n ? m[9 + c] : 0.0);
                    }
                }
                break;
            }
            case 231: {
                sf.kind = SurfNurbs;
                const KnotVector u = knot_vector(r), v = knot_vector(r);
                const bool rat = r.i16() != 0;
                const std::size_t nu = u.poles(), nv = v.poles();
                sf.p = {double(u.degree), double(v.degree), double(nu), double(nv), rat ? 1.0 : 0.0};
                for (const KnotVector* kv : {&u, &v}) for (double k : kv->expanded()) sf.p.push_back(k);
                vec(int(3 * nu * nv));
                if (rat) vec(int(nu * nv));
                if (o.warned) warn(warnings_.at(index_.at(id)), id);
                // After the weights: 4 i16, the parameter box u0 u1 v0 v1 (the varint dialect; the 2015+ block, which ends with
                // two bytes 07, has another layout). A circle p-curve's centre is in the box, the other p-curves in the knots
                const bool closing = r.left() >= 2 && r.b[r.b.size - 1] == 0x07 && r.b[r.b.size - 2] == 0x07;
                if (!r.fixed && !closing && r.left() >= 8 + 32) {
                    r.k += 8;
                    double bx[4];
                    for (double& x : bx) x = r.f64();
                    if (std::isfinite(bx[0] + bx[1] + bx[2] + bx[3]) && bx[1] > bx[0] && bx[3] > bx[2])
                        box_shift_[std::uint32_t(out_.surfaces.size())] = {sf.p[5] - bx[0], sf.p[5 + u.expanded().size()] - bx[2]};
                }
                break;
            }
            default: throw DecodeError(ErrorCode::Unsupported, "surface type " + std::to_string(o.type), o.at);
        }
        const auto i = std::uint32_t(out_.surfaces.size());
        out_.surfaces.push_back(std::move(sf));
        surface_[id] = i;
        return i;
    }

    // c + Rot(angle) (a cos q, b sin q), q = rate t, as an expression: each coordinate is c + A cos(d - q).
    static std::vector<double> ellipse(double cx, double cy, double a, double b, double angle, double t0, double t1, double rate) {
        std::vector<double> p{t0, t1, 0, 0};
        auto coordinate = [&](double c, double x, double y) {  // c + x cos q + y sin q
            for (double v : {2.0, 4.0, std::hypot(x, y), std::atan2(y, x), rate, c, 0.0}) p.push_back(v);
        };
        const double ca = std::cos(angle), sa = std::sin(angle);
        coordinate(cx, a * ca, -b * sa);
        coordinate(cy, a * sa, b * ca);
        return p;
    }

    // Hyperbola p-curve (154: c[2] X[2] Y[2] a b t0 t1): (u, v) = c + a sqrt(1 + (t / b)^2) X + t Y, t the coordinate along Y
    // (CATIA's stored tessellation, FINDINGS.md). The IR keeps t (PcHyperbola); t0 t1 is the curve's range.
    struct Hyperbola {
        double v[8], t0, t1;
        explicit Hyperbola(Rd r) {
            if (r.b.size != 80) bad("hyperbola payload length", r.at);
            for (double& x : v) x = r.f64();
            t0 = r.f64(); t1 = r.f64();
            bool finite = t1 > t0;
            for (double x : v) finite = finite && std::isfinite(x);
            if (!(v[6] > 0 && v[7] > 0 && finite)) bad("hyperbola axes or range", r.at);
        }
        std::vector<double> ir() const { return {v, v + 8}; }
    };

    // Extrusion (210: d[3] v0 v1, scale, offset, u0 u1 ...): the profile's parameter is u + offset (the scale is 1 in every record).
    double extrusion_offset(const Obj& o) const {
        Rd r = rd(o);
        if (r.left() < 56) return 0;
        r.k += 40;
        const double scale = r.f64(), off = r.f64();
        if (scale != 1) throw DecodeError(ErrorCode::Unsupported, "extrusion with a profile parameter scale not decoded", o.at);
        return off;
    }

    // Adds `off` to the parameter t of an expression's leaves.
    static void move_expr(std::vector<double>& p, std::size_t& k, double off) {
        const int code = int(p[k]);
        const std::size_t nv = std::size_t(p[k + 1]);
        double* v = p.data() + k + 2;
        if (code == 1) { v[0] += off * (v[1] + off * v[2]); v[1] += 2 * off * v[2]; }
        else if (code == 2) v[1] -= v[2] * off;
        else if (code == 7) v[3] += v[2] * off;
        k += 2 + nv;
        for (std::size_t kids = std::size_t(p[k++]); kids > 0; --kids) move_expr(p, k, off);
    }

    // A p-curve with its parameter moved: moved(u) = curve(u + off).
    std::uint32_t moved(std::uint32_t i, double off) {
        Ir::PCurve pc = out_.pcurves[i];
        switch (pc.kind) {
            case PcLine:
                pc.p[0] += off * pc.p[2];
                pc.p[1] += off * pc.p[3];
                break;
            case PcCircle: {  // c + r (cos a, sin a), a = (u + off) / (r s)
                const double cx = pc.p[0], cy = pc.p[1], rad = pc.p[2], rate = 1 / (pc.p[2] * pc.p[3]);
                pc.kind = PcExpr;
                pc.p = {0, 0, 0, 0, 2, 4, rad, -off * rate, rate, cx, 0, 2, 4, rad, 0.5 * 3.14159265358979323846 - off * rate, rate, cy, 0};
                break;
            }
            case PcHermite:
                for (std::size_t k = 1; k <= std::size_t(pc.p[0]); ++k) pc.p[k] -= off;
                break;
            case PcBSpline:
                for (std::size_t k = 2; k < 2 + std::size_t(pc.p[1]); ++k) pc.p[k] -= off;
                break;
            case PcExpr: {
                pc.p[0] -= off;
                pc.p[1] -= off;
                std::size_t k = 4;
                move_expr(pc.p, k, off);
                move_expr(pc.p, k, off);
                break;
            }
            default: throw DecodeError(ErrorCode::Unsupported, "profile with a parameter offset not decoded", 0);
        }
        out_.pcurves.push_back(std::move(pc));
        return std::uint32_t(out_.pcurves.size() - 1);
    }

    // A circle or ellipse in space (101, 102: o X Y, radii, t0 t1 s offset), as a p-curve on its own plane.
    std::uint32_t conic(std::uint32_t id) {
        if (auto it = pcurve_.find(id); it != pcurve_.end()) return it->second;
        const Obj& o = obj(id);
        Rd r = rd(o);
        Ir::Surface plane;
        plane.id = id;
        plane.kind = SurfPlane;
        for (int i = 0; i < 9; ++i) plane.p.push_back(r.f64());
        const bool circle = o.type == 101;
        const double a = r.f64(), b = circle ? a : r.f64(), t0 = r.f64(), t1 = r.f64(), s = r.f64();
        r.f64();  // offset: not part of the curve
        if (r.left() != 0) bad("conic payload length", o.at);
        if (!(a > 0 && b > 0 && s != 0 && std::isfinite(a * b * t0 * t1 * s))) bad("conic radii or range", o.at);
        if (!circle && s != 1) throw DecodeError(ErrorCode::Unsupported, "ellipse with a parameter scale not decoded", o.at);
        Ir::PCurve pc;
        pc.id = id;
        pc.surface = std::uint32_t(out_.surfaces.size());
        out_.surfaces.push_back(std::move(plane));
        pc.kind = PcExpr;
        pc.p = ellipse(0, 0, a, b, 0, t0, t1, circle ? 1 / (a * s) : 1 / std::hypot(a, b));
        const auto i = std::uint32_t(out_.pcurves.size());
        out_.pcurves.push_back(std::move(pc));
        pcurve_[id] = i;
        return i;
    }

    std::uint32_t pcurve(std::uint32_t id) {
        if (auto it = pcurve_.find(id); it != pcurve_.end()) return it->second;
        const Obj& o = obj(id);
        Ir::PCurve pc;
        pc.id = id;
        pc.surface = surface(first(o));
        Rd r = rd(o);
        switch (o.type) {
            case 150:
                pc.kind = PcLine;
                if (o.p.size == 48) {
                    for (int i = 0; i < 4; ++i) pc.p.push_back(r.f64());
                    r.k += 16;  // t0 t1
                    } else if (o.p.size == 64) {
                    pc.p.push_back(r.f64());
                    pc.p.push_back(r.f64());
                    r.f64();
                    pc.p.push_back(r.f64());
                    pc.p.push_back(r.f64());
                    r.k += 16;  // t0 t1
                    } else {
                    bad("line p-curve payload length", o.at);
                }
                break;
            case 151: {
                pc.kind = PcCircle;
                pc.p.push_back(r.f64());
                pc.p.push_back(r.f64());
                r.i32();
                r.i32();
                const double rad = r.f64();
                r.k += 16;  // t0 t1
                pc.p.push_back(rad);
                pc.p.push_back(r.f64());
                // on a NURBS surface the centre is in the surface's parameter box, the other p-curves are in its knots
                if (auto it = box_shift_.find(pc.surface); it != box_shift_.end()) { pc.p[0] += it->second[0]; pc.p[1] += it->second[1]; }
                break;
            }
            case 152: {
                // ellipse: c, i32 i32, a b angle t0 t1 s offset; c + Rot(angle) (a cos q, b sin q), q = t / sqrt(a^2 + b^2),
                // written as an expression: each coordinate is c + A cos(d - q)
                pc.kind = PcExpr;
                const double c0 = r.f64(), c1 = r.f64();
                r.i32();
                r.i32();
                const double ea = r.f64(), eb = r.f64(), angle = r.f64(), t0 = r.f64(), t1 = r.f64();
                const double scale = r.f64();
                if (r.left() == 8) r.f64();  // offset (absent in the oldest releases): not part of the curve
                if (r.left() != 0) bad("ellipse payload length", o.at);
                if (!(ea > 0 && eb > 0 && std::isfinite(ea * eb * angle * c0 * c1 * t0 * t1))) bad("ellipse axes or range", o.at);
                if (scale != 1) throw DecodeError(ErrorCode::Unsupported, "ellipse p-curve with a parameter scale not decoded", o.at);
                pc.p = ellipse(c0, c1, ea, eb, angle, t0, t1, 1 / std::hypot(ea, eb));
                break;
            }
            case 160: {
                pc.kind = PcHermite;
                const KnotVector kv = knot_vector(r);
                const auto n = std::size_t(r.i16());
                r.i16();
                if (n != kv.knots.size()) bad("Hermite value count differs from the knot count", r.at + r.k);
                pc.p.push_back(double(n));
                pc.p.insert(pc.p.end(), kv.knots.begin(), kv.knots.end());
                for (std::size_t i = 0; i < 4 * n; ++i) pc.p.push_back(r.f64());
                const bool has2 = r.i16() != 0;
                pc.p.push_back(has2 ? 1.0 : 0.0);
                if (has2) for (std::size_t i = 0; i < 2 * n; ++i) pc.p.push_back(r.f64());
                break;
            }
            case 155: {
                pc.kind = PcExpr;
                for (int i = 0; i < 4; ++i) pc.p.push_back(r.f64());
                const bool linear = s_.version.compare(0, 4, "CGA-") == 0;  // CGA-V2 polynomials have no t^2 term
                expr(r, pc.p, 0, linear);
                expr(r, pc.p, 0, linear);
                if (r.left() != 0) bad("expression p-curve payload length", o.at);
                break;
            }
            case 154:
                pc.kind = PcHyperbola;
                pc.p = Hyperbola(r).ir();
                break;
            case 170: {
                pc.kind = PcBSpline;
                if (r.i16() != 0) bad("B-spline p-curve form", r.at + r.k);
                bspline(r, knot_vector(r), 2, false, pc.p);
                break;
            }
            default: throw DecodeError(ErrorCode::Unsupported, "p-curve type " + std::to_string(o.type), o.at);
        }
        const auto i = std::uint32_t(out_.pcurves.size());
        out_.pcurves.push_back(std::move(pc));
        pcurve_[id] = i;
        return i;
    }

    // One record of an edge curve's maps: the edge's range a0..a1 on the first curve, b0..b1 on the mapped one. at(q) is the
    // parameter on the mapped curve for q on the first: 1 identity, 2 affine, 3 scale (b = (a - off) / s), 5 table.
    struct EdgeMap {
        int map = 0;
        double a0 = 0, a1 = 0, b0 = 0, b1 = 0, s = 0, off = 0, tol = 0;
        Rd table{{}, false};  // map 5: m parameters, then their m images; in pairs (parameter, image) before CXR5
        std::uint32_t m = 0;
        bool pairs = false;
        double entry(std::size_t i) const { Rd r = table; r.k += 8 * (pairs ? 2 * (i % m) + i / m : i); return r.f64(); }
        double at(double q) const {
            if (map == 2) return a1 != a0 ? b0 + (q - a0) * (b1 - b0) / (a1 - a0) : b0;
            if (map == 3) return (q - off) / s;
            if (map != 5) return q;
            std::size_t lo = 0, hi = m;  // first entry above q
            while (lo < hi) {
                const std::size_t mid = (lo + hi) / 2;
                if (q < entry(mid)) hi = mid;
                else lo = mid + 1;
            }
            const std::size_t i = std::min(std::max<std::size_t>(lo, 1), std::size_t(m) - 1) - 1;
            const double x0 = entry(i), h = entry(i + 1) - x0, y0 = entry(m + i);
            return h != 0 ? y0 + (q - x0) / h * (entry(m + i + 1) - y0) : y0;
        }
    };
    // The records of an edge curve; f[i]: the map onto refs[i] (f[0], the first curve, is the identity).
    struct EdgeMaps { std::vector<EdgeMap> records, f; };

    EdgeMaps edge_maps(const Obj& ec) const {
        Rd r = rd(ec);
        EdgeMaps e;
        if (s_.version.compare(0, 8, "CGA-V2R1") == 0) {  // u32 n, f64 tol, n x {i32 1, f64 t0 t1, i32 1}, i32 1, i16 direction[n]
            const std::uint32_t n = r.count();
            if (n != ec.refs.size()) bad("edge-curve ranges differ from its curves", ec.at);
            const double tol = r.f64();
            for (std::uint32_t j = 0; j < n; ++j) {
                EdgeMap m;
                m.tol = tol;
                m.map = j ? 2 : 0;  // affine from the first curve's range
                r.i32();
                m.b0 = r.f64(); m.b1 = r.f64();
                r.i32();
                m.a0 = j ? e.f[0].b0 : m.b0; m.a1 = j ? e.f[0].b1 : m.b1;
                e.f.push_back(m);
            }
            r.i32();
            for (std::uint32_t j = 0; j < n; ++j)
                if (r.i16() != 1) throw DecodeError(ErrorCode::Unsupported, "CGA-V2R1 edge curve with a reversed curve not decoded", ec.at);
            if (r.left() != 0) bad("edge-curve payload length", ec.at);
            e.records = e.f;
            return e;
        }
        e.f.emplace_back();
        const std::uint32_t n = r.count();
        bool tail = false;
        for (std::uint32_t j = 0; j < n; ++j) {
            EdgeMap m;
            m.map = r.i16();
            m.a0 = r.f64(); m.a1 = r.f64();
            m.tol = r.f64();
            if (m.map == 0) { e.records.push_back(m); continue; }
            const double b0 = r.f64(), b1 = r.f64();
            if (m.map == 1) {
                r.f64();
            } else {
                m.b0 = b0; m.b1 = b1;
                if (m.map == 3) {
                    m.s = r.f64(); m.off = r.f64();
                } else if (m.map == 5) {
                    m.m = r.count();
                    if (m.m < 2) bad("edge-curve table of fewer than 2 entries", r.at + r.k);
                    m.pairs = pair_tables_;
                    m.table = r;
                    r.need(16 * std::size_t(m.m));
                    r.k += 16 * std::size_t(m.m);
                } else if (m.map != 2) {
                    bad("edge-curve map " + std::to_string(m.map), r.at + r.k);
                }
                tail = true;
            }
            e.records.push_back(m);
            e.f.push_back(m);
        }
        if (tail) r.k += 24;
        if (r.left() != 4) bad("edge-curve payload length", ec.at);
        // some compact edge curves list their curves twice (A B A B) with the maps of the first copy
        const std::size_t h = ec.refs.size() / 2;
        if (e.f.size() == h && ec.refs.size() == 2 * h && std::equal(ec.refs.begin(), ec.refs.begin() + h, ec.refs.begin() + h)) e.f.insert(e.f.end(), e.f.begin(), e.f.begin() + std::ptrdiff_t(h));
        if (e.f.size() != ec.refs.size()) bad("edge-curve maps differ from its curves", ec.at);
        return e;
    }

    static bool is_edge_curve(std::uint16_t t) { return t == 191 || t == 192 || t == 193; }

    // Parameter on `target` of the point with parameter q on curve `c`, following edge curves
    // (which may nest: an edge curve can list another edge curve among its curves).
    std::optional<double> through(std::uint32_t c, double q, std::uint32_t target, int depth) {
        if (c == target) return q;
        const Obj& e = obj(c);
        if (!is_edge_curve(e.type) || depth > 8) return std::nullopt;
        const EdgeMaps maps = edge_maps(e);
        for (std::size_t j = 0; j < e.refs.size(); ++j)
            if (auto r = through(e.refs[j], maps.f[j].at(q), target, depth + 1)) return r;
        return std::nullopt;
    }

    // Start parameter of segment `span` (1-based) of curve `c`: a point's parameter is an offset
    // within that segment. Hermite and B-spline p-curves have one segment per knot interval; an edge curve's
    // parameter is its first curve's. Single-segment curves only use span 1.
    double span_start(std::uint32_t c, std::int32_t span, std::size_t at) {
        const Obj& o = obj(c);
        if (is_edge_curve(o.type)) return span_start(first(o), span, at);
        // B-spline segments (2D 170, 3D 130) start at their knots, the first one included (a knot range
        // need not start at 0)
        if (span == 1 && o.type != 160 && o.type != 170 && o.type != 130) return 0;
        if (o.type == 160 || o.type == 170 || o.type == 130) {
            Rd r = rd(o);
            if (o.type == 170) r.i16();
            const KnotVector kv = knot_vector(r);
            // segment numbers are shifted by the knot vector's offset field (by a positive one on Hermite curves only)
            // and count from the knot at parameter 0 (`before` knots precede it)
            const std::int32_t j = span + (o.type == 160 ? kv.first : std::min(kv.first, 0)) + kv.before;
            if (j < 1 || std::size_t(j) >= kv.knots.size()) bad("point segment " + std::to_string(span) + " outside curve " + std::to_string(c) + " (first " + std::to_string(kv.first) + ", before " + std::to_string(kv.before) + ", " + std::to_string(kv.knots.size()) + " knots)", at);
            return kv.knots[std::size_t(j) - 1];
        }
        throw DecodeError(ErrorCode::Unsupported, "point segment " + std::to_string(span) + " on curve type " + std::to_string(o.type), at);
    }

    // Parameter of a point (type 14: parameters on several curves) on p-curve `pc`.
    double point_param(std::uint32_t point, std::uint32_t pc) {
        const Obj& pt = obj(point);
        Rd r = rd(pt);
        const std::uint32_t n = r.count();
        if (n != pt.refs.size()) bad("point parameter count differs from its curves", pt.at);
        std::vector<double> q(n);
        std::vector<std::int32_t> span(n);
        for (std::uint32_t i = 0; i < n; ++i) { q[i] = r.f64(); span[i] = r.i32(); }
        if (r.left() != 0) bad("point payload length", pt.at);
        // a curve's segment start is read only when that curve is tried (the others may not have decoded)
        for (std::uint32_t i = 0; i < n; ++i)
            if (auto t = through(pt.refs[i], q[i] + span_start(pt.refs[i], span[i], pt.at), pc, 0)) return *t;
        throw DecodeError(ErrorCode::Unsupported, "p-curve " + std::to_string(pc) + " not reachable from point " + std::to_string(point), pt.at);
    }

    std::uint32_t vertex(std::uint32_t id) {
        auto [it, fresh] = vertex_.emplace(id, std::uint32_t(vertex_.size()));
        return it->second;
    }

    std::uint32_t edge(std::uint32_t id, std::uint32_t v0, std::uint32_t v1) {
        if (auto it = edge_.find(id); it != edge_.end()) return it->second;
        Ir::Edge ed{vertex(v0), vertex(v1), id};
        // the largest tolerance stored in the maps of the edge's curve (0: the edge has none)
        if (const Obj& e = obj(id); !e.refs.empty() && usable(e.refs[0]) && is_edge_curve(obj(e.refs[0]).type))
            for (const EdgeMap& m : edge_maps(obj(e.refs[0])).records) ed.tol = std::max(ed.tol, m.tol);
        const auto i = std::uint32_t(out_.edges.size());
        out_.edges.push_back(ed);
        edge_[id] = i;
        return i;
    }

    // Appends the loop's coedges (throws when the loop cannot be decoded).
    void loop(std::uint32_t id) {
        const Obj& l = obj(id);
        // V5R8 and later end the references with the surface; the oldest releases do not.
        // CGA-V2R1: (pcurve, edge, start point, start vertex, end point, end vertex)*n, the loop itself, its face; its edges
        // reference their edge curve only.
        const bool inline_ends = l.refs.size() % 6 == 2 && l.refs[l.refs.size() - 2] == id;
        const bool with_surface = !inline_ends && l.refs.size() % 2 == 1;
        const std::size_t stride = inline_ends ? 6 : 2, n = l.refs.size() / stride;
        if (n == 0) bad("loop without coedges", l.at);
        Rd r = rd(l);
        if (r.var() != n) bad("loop count differs from its coedges", l.at);
        const std::size_t flags = 2 * (3 * n + (with_surface ? 4 : 3));
        // A non-zero closing i16 (3, or 1 in compact streams) announces a 73-byte block (not decoded;
        // it holds no topology).
        const bool block = with_surface && r.left() == flags + 73 && load_u16(r.b.data + r.k + flags - 2, s_.big) != 0;
        if (r.left() != flags && !block) throw DecodeError(ErrorCode::Unsupported, "loop flag layout of " + std::to_string(r.left()) + " bytes", l.at);
        r.i16();
        r.i16();
        std::vector<Ir::Coedge> ces;
        for (std::size_t j = 0; j < n; ++j) {
            r.i16();
            const int sense = r.i16();
            r.i16();
            const std::uint32_t pcid = l.refs[stride * j], eid = l.refs[stride * j + 1];
            const Obj& e = obj(eid);
            std::uint32_t ends[4];  // v0 v1 p0 p1
            if (inline_ends) {
                const std::uint32_t* q = l.refs.begin() + 6 * j + 2;
                ends[0] = q[1]; ends[1] = q[3]; ends[2] = q[0]; ends[3] = q[2];
            } else {  // an edge: [edge curve,] v0 v1 p0 p1
                if (e.refs.size() != 5 && e.refs.size() != 4) bad("edge without its vertices and points", e.at);
                std::copy(e.refs.end() - 4, e.refs.end(), ends);
            }
            Ir::Coedge c;
            c.pcurve = pcurve(pcid);
            c.edge = edge(eid, ends[0], ends[1]);
            c.sense = sense < 0 ? -1 : 1;
            c.t0 = point_param(ends[2], pcid);
            c.t1 = point_param(ends[3], pcid);
            // equal parameters at two distinct vertices: a degenerate edge (zero length in 3D in every case
            // checked), or a point that resolves to the same end twice (FINDINGS, open item 3)
            if (const auto& ed = out_.edges[c.edge]; ed.v0 != ed.v1 && std::abs(c.t1 - c.t0) <= 1e-9 * std::max({1.0, std::abs(c.t0), std::abs(c.t1)}))
                warn("coedge with equal start and end parameters between distinct vertices (degenerate edge, or a point resolved to the same end twice)", eid);
            ces.push_back(c);
        }
        out_.loops.push_back({std::uint32_t(out_.coedges.size()), std::uint32_t(n)});
        out_.coedges.insert(out_.coedges.end(), ces.begin(), ces.end());
    }

    std::optional<std::uint32_t> face(std::uint32_t id) {
        if (auto it = face_.find(id); it != face_.end()) return it->second;
        const auto r = decode_face(id);
        face_[id] = r;
        return r;
    }

    std::optional<std::uint32_t> decode_face(std::uint32_t id) {
        const Obj& f = obj(id);
        const auto nc = out_.coedges.size(), nl = out_.loops.size();
        try {
            if (f.refs.size() < 2) bad("face without surface and loop", f.at);
            Rd r = rd(f);
            Ir::Face fc;
            fc.id = id;
            const bool surface_last = obj(f.refs[0]).type == 521;  // CGA-V2R1: the loops, then the surface
            const std::size_t last = f.refs.size() - 1;
            fc.surface = surface(f.refs[surface_last ? last : 0]);
            fc.sense = r.i16() < 0 ? -1 : 1;
            fc.first_loop = std::uint32_t(out_.loops.size());
            for (std::size_t i = 0; i <= last; ++i)
                if (i != (surface_last ? last : 0)) loop(f.refs[i]);
            fc.loops = std::uint32_t(out_.loops.size()) - fc.first_loop;
            out_.faces.push_back(fc);
            return std::uint32_t(out_.faces.size() - 1);
        } catch (const DecodeError& e) {
            out_.coedges.resize(nc);
            out_.loops.resize(nl);
            out_.skipped.push_back({id, 512, e.what()});
            return std::nullopt;
        }
    }

    void shell(std::uint32_t id) {
        Ir::Shell sh;
        sh.id = id;
        sh.solid = solid_.count(id) != 0;
        try {
            const Obj& s = obj(id);
            Rd r = rd(s);
            const std::uint32_t n = r.var();
            const bool self = s.refs.size() == std::size_t(n) + 1 && s.refs[n] == id;  // CGA-V2R1: the shell itself after its faces
            if (n != s.refs.size() && !self) bad("shell count differs from its faces", s.at);
            r.i16();
            std::vector<int> senses(n);
            for (auto& x : senses) x = r.i16();
            r.i16();
            if (r.left() != 0) bad("shell payload length", s.at);
            for (std::uint32_t i = 0; i < n; ++i)
                if (auto f = face(s.refs[i])) { sh.faces.push_back(*f); sh.senses.push_back(senses[i] < 0 ? -1 : 1); }
        } catch (const DecodeError& e) {
            out_.skipped.push_back({id, 520, e.what()});
            return;
        }
        shell_[id] = std::uint32_t(out_.shells.size());
        out_.shells.push_back(std::move(sh));
    }
};

}  // namespace

Ir decode(const Stream& stream, const std::vector<std::vector<std::uint32_t>>& visible, const DecodeOptions& options) {
    if (stream.varint_bodies) return Decoder(stream, visible, nullptr, options).run();
    const auto layout = compact_layout(stream);
    if (!layout) throw DecodeError(ErrorCode::Unsupported, std::string("CGM ") + dialect_name(stream.dialect) + " dialect bodies of level " + std::to_string(stream.level) + " (" + stream.version + ") not decoded", 0);
    return Decoder(stream, visible, &*layout, options).run();
}

std::vector<std::uint8_t> serialize(const Ir& ir) { return brep::encode(ir); }

}  // namespace cadcore::formats::catia::cgm
