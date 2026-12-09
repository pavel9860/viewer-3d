#include "encode/catpart/cgm_from_ir.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <limits>
#include <map>
#include <optional>

#include "encode/common.hpp"
#include "formats/catia/cgm_model.hpp"

namespace cadcore::enc::catpart {
namespace {

namespace cg = formats::catia::cgm;
constexpr double kPi = 3.14159265358979323846;
// Parameter box of a plane, and of any parameter no face bounds: the extent V5R19 writes for unbounded planes.
constexpr double kFar = 1.0e7;

[[noreturn]] void unsupported(const std::string& what) { fail(EncodeErrorCode::Unsupported, "CATPart: " + what); }
[[noreturn]] void invalid(const std::string& what) { fail(EncodeErrorCode::InvalidScene, "CATPart: " + what); }

// Distinct knots and their multiplicities of an expanded knot vector.
struct Knots {
    int degree = 0;
    std::vector<double> k;
    std::vector<int> m;
};
Knots compress(int degree, const double* x, std::size_t n) {
    Knots r;
    r.degree = degree;
    for (std::size_t i = 0; i < n; ++i) {
        if (!r.k.empty() && x[i] == r.k.back()) ++r.m.back();
        else { r.k.push_back(x[i]); r.m.push_back(1); }
    }
    if (r.k.size() < 2) invalid("knot vector with fewer than 2 distinct knots");
    return r;
}
// i32 degree, i32 0, i32 first (0), i32 n, i32 before (0), f64 knots[n], i32 mults[n].
void put_knots(Payload& p, const Knots& kv) {
    p.i32(kv.degree);
    p.i32(0);
    p.i32(0);
    p.i32(std::int32_t(kv.k.size()));
    p.i32(0);
    for (double x : kv.k) p.f64(x);
    for (int m : kv.m) p.i32(m);
}
// Segment (1-based) of the distinct knots that holds t, and t's offset from its start (the point grammar, cgm_model.hpp).
std::pair<std::int32_t, double> segment(const std::vector<double>& k, double t) {
    std::size_t s = 1;
    while (s + 1 < k.size() && t >= k[s]) ++s;
    return {std::int32_t(s), t - k[s - 1]};
}

struct Box {
    double u0 = std::numeric_limits<double>::infinity(), u1 = -u0, v0 = u0, v1 = -u0;
    void add(double u, double v) { u0 = std::min(u0, u); u1 = std::max(u1, u); v0 = std::min(v0, v); v1 = std::max(v1, v); }
    bool empty() const { return !(u1 >= u0); }
};

class Writer {
public:
    explicit Writer(const brep::Model& m) : m_(m) {}

    CgmModel run() {
        check();
        ranges();
        boxes();
        // surfaces and p-curves reference each other (extrusion profiles): their ids are fixed first
        for (std::size_t i = 0; i < m_.surfaces.size(); ++i) surface_ids_.push_back(next_++);
        for (std::size_t i = 0; i < m_.pcurves.size(); ++i) pcurve_ids_.push_back(next_++);
        for (std::size_t i = 0; i < m_.surfaces.size(); ++i) surface(i);
        for (std::size_t i = 0; i < m_.pcurves.size(); ++i) pcurve(i);
        edges();
        std::vector<std::uint32_t> face_ids(m_.faces.size());
        for (std::size_t f = 0; f < m_.faces.size(); ++f) face_ids[f] = face(f);
        std::vector<std::uint32_t> shell_ids(m_.shells.size());
        for (std::size_t s = 0; s < m_.shells.size(); ++s) {
            const auto& sh = m_.shells[s];
            Record& r = add(520);
            Payload& p = r.payload;
            p.varint(std::uint32_t(sh.faces.size()));
            p.i16(3);
            for (std::size_t i = 0; i < sh.faces.size(); ++i) {
                r.refs.push_back(face_ids.at(sh.faces[i]));
                p.i16(i < sh.senses.size() && sh.senses[i] < 0 ? -1 : 1);
            }
            p.i16(-1);
            shell_ids[s] = r.id;
        }
        // a solid shell bounds a volume (513) of a lump (525); one lump per body, and one for each solid shell no body lists
        std::vector<bool> in_body(m_.shells.size(), false);
        for (const auto& bd : m_.bodies)
            for (std::uint32_t s : bd.shells) in_body.at(s) = true;
        for (std::size_t s = 0; s < m_.shells.size(); ++s)
            if (m_.shells[s].solid && !in_body[s]) lump({shell_ids[s]});
        for (const auto& bd : m_.bodies) {
            std::vector<std::uint32_t> solids, sheets;
            for (std::uint32_t s : bd.shells) (m_.shells.at(s).solid ? solids : sheets).push_back(shell_ids.at(s));
            std::vector<std::uint32_t> refs;
            if (!solids.empty()) refs.push_back(lump(solids));
            refs.insert(refs.end(), sheets.begin(), sheets.end());
            Record& b = add(500);
            b.flags = 0x13;
            b.refs = refs;
            b.payload.u8(1);
            b.payload.u32(0);
            b.payload.i16(std::int16_t(kBodyTag));
            out_.bodies.push_back(b.id);
        }
        return std::move(out_);
    }

private:
    const brep::Model& m_;
    CgmModel out_;
    std::uint32_t next_ = 1;
    std::vector<std::uint32_t> surface_ids_, pcurve_ids_, edge_ids_;
    std::vector<std::array<double, 2>> range_;  // per p-curve: the span of its coedges' parameters
    std::vector<Box> box_;                       // per surface: the (u, v) its faces' p-curves reach
    std::vector<std::vector<std::uint32_t>> edge_coedges_;

    // 525 lump -> 513 volume bounded by `shells`; the lump's id.
    std::uint32_t lump(const std::vector<std::uint32_t>& shells) {
        Record& vol = add(513);
        vol.refs = shells;
        const std::uint32_t vid = vol.id;
        Record& l = add(525);
        l.refs = {vid};
        l.payload.i32(1);
        l.payload.i16(3);
        return l.id;
    }

    Record& add(std::uint16_t type, std::uint32_t id = 0) {
        out_.records.emplace_back();
        Record& r = out_.records.back();
        r.id = id ? id : next_++;
        r.type = type;
        return r;
    }

    void check() {
        if (m_.version != 2 || !m_.curves.empty()) unsupported("models with 3D edge curves (IR v3) are not written");
        auto idx = [](std::size_t i, std::size_t n, const char* what) { if (i >= n) invalid(std::string(what) + " index out of range"); };
        for (const auto& c : m_.coedges) {
            if (c.pcurve == brep::kNone) unsupported("coedge without a p-curve");
            idx(c.pcurve, m_.pcurves.size(), "p-curve");
            idx(c.edge, m_.edges.size(), "edge");
        }
        for (const auto& pc : m_.pcurves) idx(pc.surface, m_.surfaces.size(), "surface");
        for (const auto& e : m_.edges) { idx(e.v0, m_.vertices.size(), "vertex"); idx(e.v1, m_.vertices.size(), "vertex"); }
        for (const auto& f : m_.faces) {
            idx(f.surface, m_.surfaces.size(), "surface");
            if (std::size_t(f.first_loop) + f.loops > m_.loops.size()) invalid("loop index out of range");
        }
        for (const auto& l : m_.loops)
            if (std::size_t(l.first) + l.count > m_.coedges.size() || l.count == 0) invalid("loop coedges out of range or empty");
    }

    void ranges() {
        range_.assign(m_.pcurves.size(), {std::numeric_limits<double>::infinity(), -std::numeric_limits<double>::infinity()});
        for (const auto& c : m_.coedges) {
            auto& r = range_[c.pcurve];
            r[0] = std::min({r[0], c.t0, c.t1});
            r[1] = std::max({r[1], c.t0, c.t1});
        }
    }

    // Sample points of p-curve i over its range, for the surfaces' parameter boxes.
    void reach(std::size_t i, Box& b) const {
        const auto& pc = m_.pcurves[i];
        const auto& p = pc.p;
        const auto r = range_[i];
        if (!(r[1] >= r[0])) return;
        switch (pc.kind) {
            case cg::PcLine:
                for (double t : {r[0], r[1]}) b.add(p[0] + t * p[2], p[1] + t * p[3]);
                return;
            case cg::PcCircle:
                for (int k = 0; k <= 64; ++k) {
                    const double t = r[0] + (r[1] - r[0]) * k / 64, a = t / (p[2] * p[3]);
                    b.add(p[0] + p[2] * std::cos(a), p[1] + p[2] * std::sin(a));
                }
                return;
            case cg::PcHermite: {  // the interpolated points (on the curve)
                const std::size_t n = std::size_t(p[0]);
                for (std::size_t k = 0; k < n; ++k) b.add(p[1 + n + k], p[1 + 2 * n + k]);
                return;
            }
            case cg::PcBSpline: {  // the poles (the curve lies in their hull)
                const std::size_t nk = std::size_t(p[1]), np = std::size_t(p[2 + nk]);
                for (std::size_t k = 0; k < np; ++k) b.add(p[4 + nk + 2 * k], p[5 + nk + 2 * k]);
                return;
            }
            default: return;
        }
    }

    void boxes() {
        box_.assign(m_.surfaces.size(), {});
        for (const auto& f : m_.faces)
            for (std::uint32_t l = f.first_loop; l < f.first_loop + f.loops; ++l)
                for (std::uint32_t c = m_.loops[l].first; c < m_.loops[l].first + m_.loops[l].count; ++c) {
                    const std::uint32_t pi = m_.coedges[c].pcurve;
                    if (m_.pcurves[pi].surface == f.surface) reach(pi, box_[f.surface]);
                }
    }

    // The range of p-curve pc's coedges, [0, 1] when none uses it.
    std::array<double, 2> range_or(std::size_t pc) const {
        const auto r = range_[pc];
        return r[1] >= r[0] ? r : std::array<double, 2>{0, 1};
    }

    // Knot vector of a Hermite curve or section surface: n distinct knots, ends of multiplicity degree + 1, interior
    // knots degree - 2 (quintic: C2, as every corpus record) or 2 (cubic).
    static Knots hermite_knots(const double* k, std::size_t n, bool quintic) {
        Knots kv;
        kv.degree = quintic ? 5 : 3;
        kv.k.assign(k, k + n);
        kv.m.assign(n, quintic ? 3 : 2);
        kv.m.front() = kv.m.back() = kv.degree + 1;
        return kv;
    }

    // 210 payload: d, v0 v1, profile scale 1, offset 0, u0 u1, i32 1, i32 2 (all V5R1x extrusions).
    static void extrusion(Payload& p, const double* d, const std::array<double, 4>& b) {
        p.f64s(d, 3);
        p.f64(b[2]);
        p.f64(b[3]);
        p.f64(1);
        p.f64(0);
        p.f64(b[0]);
        p.f64(b[1]);
        p.i32(1);
        p.i32(2);
    }

    // An ellipse p-curve (152: c, i32 1, i32 1, a b angle, t0 t1, s 1, offset) for p-curve pc when it is the reader's
    // ellipse expression (cgm_model.cpp, ellipse: each coordinate c + A cos(d - q), q = t / hypot(a, b)). Revolution
    // profiles must be p-curves of the classes the reader takes there (150, 151, 152, 160, 170), not expressions.
    std::optional<std::uint32_t> ellipse(std::size_t pc) {
        const auto& c = m_.pcurves[pc];
        const auto& p = c.p;
        if (c.kind != cg::PcExpr || p.size() != 18 || p[2] != 0 || p[3] != 0) return std::nullopt;
        if (p[4] != 2 || p[5] != 4 || p[10] != 0 || p[11] != 2 || p[12] != 4 || p[17] != 0 || p[8] != p[15]) return std::nullopt;
        const double A1 = p[6], d1 = p[7], A2 = p[13], d2 = p[14], rate = p[8];
        // c + x cos q + y sin q per coordinate: x = A cos d, y = A sin d; (x1, x2) = a (cos g, sin g), (y1, y2) = b (-sin g, cos g)
        const double x1 = A1 * std::cos(d1), y1 = A1 * std::sin(d1), x2 = A2 * std::cos(d2), y2 = A2 * std::sin(d2);
        const double a = std::hypot(x1, x2), b = std::hypot(y1, y2), g = std::atan2(x2, x1);
        if (!(a > 0 && b > 0) || std::abs(rate * std::hypot(a, b) - 1) > 1e-14) return std::nullopt;
        Record& r = add(152);
        r.refs = {surface_ids_[c.surface]};
        r.payload.f64(p[9]);
        r.payload.f64(p[16]);
        r.payload.i32(1);
        r.payload.i32(1);
        for (double x : {a, b, g, p[0], p[1], 1.0, p[0]}) r.payload.f64(x);
        return r.id;
    }

    // A 3D circle or ellipse (101 / 102: o X Y, radii, t0 t1, s, offset) for p-curve pc when it is one: an expression of the
    // reader's conic form (cgm_model.cpp, conic: c + a cos q X + b sin q Y, q = rate t, on a plane o X Y) on a plane. A
    // revolution's profile must be such a record: the reader takes 101 / 102 there, not an expression (155).
    std::optional<std::uint32_t> conic(std::size_t pc) {
        const auto& c = m_.pcurves[pc];
        const auto& s = m_.surfaces[c.surface];
        const auto& p = c.p;
        if (c.kind != cg::PcExpr || s.kind != cg::SurfPlane || p.size() != 18 || p[2] != 0 || p[3] != 0) return std::nullopt;
        // u: 2 4 a 0 rate 0 0; v: 2 4 b pi/2 rate 0 0
        const double a = p[6], b = p[13], rate = p[8];
        if (p[4] != 2 || p[5] != 4 || p[7] != 0 || p[9] != 0 || p[10] != 0 || p[11] != 2 || p[12] != 4 || p[14] != 0.5 * kPi ||
            p[15] != rate || p[16] != 0 || p[17] != 0 || !(a > 0 && b > 0 && rate > 0))
            return std::nullopt;
        const bool circle = a == b;
        if (!circle && std::abs(rate * std::hypot(a, b) - 1) > 1e-15) return std::nullopt;  // ellipses have s = 1
        Record& r = add(circle ? 101 : 102);
        r.payload.f64s(s.p.data(), 9);
        r.payload.f64(a);
        if (!circle) r.payload.f64(b);
        r.payload.f64(p[0]);
        r.payload.f64(p[1]);
        r.payload.f64(circle ? 1 / (a * rate) : 1.0);
        r.payload.f64(p[0]);
        return r.id;
    }

    // The record of a profile at p[at] (cgm_model.hpp: 1 pcurve | 2 line | 3 B-spline); t: its parameter range.
    std::uint32_t profile(const std::vector<double>& p, std::size_t at, std::size_t surface, std::array<double, 2>& t) {
        const int form = int(p[at]);
        const Box& b = box_[surface];
        if (form == 1) {
            if (p.size() != at + 2) invalid("profile values");
            const auto pc = std::size_t(p[at + 1]);
            if (p[at + 1] != double(pc) || pc >= m_.pcurves.size()) invalid("profile p-curve index");
            t = range_or(pc);
            if (const auto c = conic(pc)) return *c;
            if (const auto e = ellipse(pc)) return *e;
            return pcurve_ids_[pc];
        }
        if (form == 2) {  // 100: o d, 1.0, t0 t1
            if (p.size() != at + 7) invalid("line profile values");
            t = b.empty() ? std::array<double, 2>{-kFar, kFar} : std::array<double, 2>{b.u0, b.u1};
            Record& r = add(100);
            r.payload.f64s(p.data() + at + 1, 6);
            r.payload.f64(1);
            r.payload.f64(t[0]);
            r.payload.f64(t[1]);
            return r.id;
        }
        if (form == 3) {  // 130: knot vector, i16 rational, poles, [weights], i16 1, i16 1, f64 0 L 1 0, u8 0
            if (p.size() < at + 3) invalid("B-spline profile values");
            const int deg = int(p[at + 1]);
            const std::size_t nk = std::size_t(p[at + 2]);
            if (p.size() < at + 5 + nk) invalid("B-spline profile values");
            const std::size_t np = std::size_t(p[at + 3 + nk]);
            const bool rat = p[at + 4 + nk] != 0;
            if (p.size() != at + 5 + nk + 3 * np + (rat ? np : 0) || nk != np + std::size_t(deg) + 1) invalid("B-spline profile values");
            const Knots kv = compress(deg, p.data() + at + 3, nk);
            t = {p[at + 3 + std::size_t(deg)], p[at + 3 + nk - std::size_t(deg) - 1]};
            Record& r = add(130);
            r.flags = 0x13;
            put_knots(r.payload, kv);
            r.payload.i16(rat ? 1 : 0);
            r.payload.f64s(p.data() + at + 5 + nk, 3 * np + (rat ? np : 0));
            r.payload.i16(1);
            r.payload.i16(1);
            for (double x : {0.0, kv.k.back() - kv.k.front(), 1.0, 0.0}) r.payload.f64(x);
            r.payload.u8(0);
            return r.id;
        }
        unsupported("profile form " + std::to_string(form));
    }

    // One expression item (cgm_model.hpp PcExpr: code nvals vals nkids kids) in the varint form.
    static void expr(Payload& out, const std::vector<double>& p, std::size_t& k, int depth) {
        if (depth > 32 || k + 2 > p.size()) invalid("expression p-curve values");
        const int code = int(p[k]);
        const std::size_t nv = std::size_t(p[k + 1]);
        if (k + 3 + nv > p.size()) invalid("expression p-curve values");
        const std::size_t nk = std::size_t(p[k + 2 + nv]);
        static constexpr int kVals[8] = {-1, 3, 4, 0, 3, -1, -1, 5};
        if (code < 1 || code > 7 || kVals[code] != int(nv)) unsupported("expression item code " + std::to_string(code));
        if ((code == 3 && nk != 2) || (code != 3 && code != 4 && nk != 0) || (code == 4 && (nk < 1 || nk > 8))) invalid("expression item children");
        out.i16(std::int16_t(code));
        if (code == 1 || code == 4) {
            out.i16(std::int16_t(code == 4 ? nk : 1));
            out.i16(0);
        }
        out.f64s(p.data() + k + 2, nv);
        k += 3 + nv;
        for (std::size_t c = 0; c < nk; ++c) expr(out, p, k, depth + 1);
    }

    // The parameter box of surface i: what its faces reach, else `full`.
    std::array<double, 4> box(std::size_t i, std::array<double, 4> full) const {
        const Box& b = box_[i];
        if (b.empty()) return full;
        return {b.u0, b.u1, b.v0, b.v1};
    }

    void surface(std::size_t i) {
        const auto& s = m_.surfaces[i];
        const std::uint32_t id = surface_ids_[i];
        const auto& p = s.p;
        auto need = [&](std::size_t n) { if (p.size() != n) invalid("surface " + std::to_string(i) + " of kind " + std::to_string(s.kind) + " has " + std::to_string(p.size()) + " values, not " + std::to_string(n)); };
        switch (s.kind) {
            case cg::SurfPlane: {
                need(9);
                Record& r = add(200, id);
                r.payload.f64s(p.data(), 9);
                r.payload.f64(1);
                r.payload.f64(1);
                for (double x : {-kFar, kFar, -kFar, kFar}) r.payload.f64(x);
                return;
            }
            case cg::SurfCylinder: {
                need(11);
                const double rad = p[9], su = p[10];
                const auto b = box(i, {0, 2 * kPi * su, -kFar, kFar});
                Record& r = add(201, id);
                r.payload.f64s(p.data(), 9);
                r.payload.f64(rad);
                r.payload.f64s(b.data(), 4);
                r.payload.f64(rad / su);
                r.payload.f64(1);
                r.payload.f64(b[0]);
                return;
            }
            case cg::SurfCone: {
                need(15);
                const auto b = box(i, {0, 2 * kPi * p[14], -kFar, kFar});
                Record& r = add(202, id);
                r.payload.f64s(p.data(), 14);
                r.payload.f64s(b.data(), 4);
                r.payload.f64(p[14]);
                r.payload.f64(1);
                r.payload.f64(0);
                r.payload.f64(b[0]);
                r.payload.f64(b[1]);
                return;
            }
            case cg::SurfSphere: {
                need(13);
                const double k = p[12], rad = std::hypot(p[3], p[4], p[5]);
                const auto b = box(i, {0, 2 * kPi * k, -0.5 * kPi * k, 0.5 * kPi * k});
                Record& r = add(203, id);
                r.payload.f64s(p.data(), 12);
                r.payload.f64(rad);
                r.payload.f64s(b.data(), 4);
                r.payload.f64(k);
                r.payload.f64(-kPi);
                return;
            }
            case cg::SurfTorus: {
                if (p.size() != 14 && p.size() != 16) need(14);
                const double su = p.size() == 16 ? p[14] : p[12], sv = p.size() == 16 ? p[15] : p[13];
                const auto b = box(i, {0, 2 * kPi * su, 0, 2 * kPi * sv});
                Record& r = add(204, id);
                r.payload.f64s(p.data(), 14);
                r.payload.f64s(b.data(), 4);
                r.payload.f64s(b.data(), 4);
                r.payload.f64(su);
                r.payload.f64(sv);
                r.payload.f64(0);
                return;
            }
            case cg::SurfNurbs: {
                if (p.size() < 5) invalid("NURBS surface header");
                const int du = int(p[0]), dv = int(p[1]);
                const std::size_t nu = std::size_t(p[2]), nv = std::size_t(p[3]);
                const bool rat = p[4] != 0;
                const std::size_t ku = nu + std::size_t(du) + 1, kv = nv + std::size_t(dv) + 1;
                need(5 + ku + kv + 3 * nu * nv + (rat ? nu * nv : 0));
                const Knots u = compress(du, p.data() + 5, ku), v = compress(dv, p.data() + 5 + ku, kv);
                Record& r = add(231, id);
                put_knots(r.payload, u);
                put_knots(r.payload, v);
                r.payload.i16(rat ? 1 : 0);
                r.payload.f64s(p.data() + 5 + ku + kv, 3 * nu * nv + (rat ? nu * nv : 0));
                for (int j = 0; j < 4; ++j) r.payload.i16(1);
                const double* ex = p.data() + 5;
                for (double x : {ex[du], ex[ku - std::size_t(du) - 1], ex[ku + std::size_t(dv)], ex[ku + kv - std::size_t(dv) - 1]}) r.payload.f64(x);
                for (double x : {1.0, 0.0, 1.0, 0.0}) r.payload.f64(x);
                r.payload.zeros(76);
                return;
            }
            case cg::SurfExtrusion: {
                // 210: refs the profile p-curve; d, v0 v1, profile scale 1, offset 0, u0 u1, i32 1, i32 2
                need(4);
                const auto pc = std::size_t(p[0]);
                if (p[0] != double(pc) || pc >= m_.pcurves.size()) invalid("extrusion profile index");
                const auto b = box(i, {range_or(pc)[0], range_or(pc)[1], -kFar, kFar});
                Record& r = add(210, id);
                r.refs = {pcurve_ids_[pc]};
                extrusion(r.payload, p.data() + 1, b);
                return;
            }
            case cg::SurfExtrusionCurve: {
                if (p.size() < 4) invalid("extrusion of a 3D curve: values");
                std::array<double, 2> t{};
                const std::uint32_t curve = profile(p, 3, i, t);
                const auto b = box(i, {t[0], t[1], -kFar, kFar});
                Record& r = add(210, id);
                r.refs = {curve};
                extrusion(r.payload, p.data(), b);
                return;
            }
            case cg::SurfOffset: {
                // 214 without a carrier (class 0): refs carrier, base (the base twice: no carrier); d, i16 0, box
                need(2);
                const auto base = std::size_t(p[0]);
                if (p[0] != double(base) || base >= m_.surfaces.size()) invalid("offset base index");
                const auto b = box(i, {-kFar, kFar, -kFar, kFar});
                Record& r = add(214, id);
                r.refs = {surface_ids_[base], surface_ids_[base]};
                r.payload.f64(p[1]);
                r.payload.i16(0);
                r.payload.f64s(b.data(), 4);
                return;
            }
            case cg::SurfRevolution: {
                // 211: refs the profile; o X Y Z, box, i32 0, i32 0, k, 3 f64 0, i32 0, f64 middle of the s range
                if (p.size() < 15) invalid("revolution values");
                std::array<double, 2> t{};
                const std::uint32_t curve = profile(p, 13, i, t);
                const auto b = box(i, {t[0], t[1], 0, 2 * kPi * p[12]});
                Record& r = add(211, id);
                r.refs = {curve};
                r.payload.f64s(p.data(), 12);
                r.payload.f64s(b.data(), 4);
                r.payload.i32(0);
                r.payload.i32(0);
                r.payload.f64(p[12]);
                r.payload.zeros(24);
                r.payload.i32(0);
                r.payload.f64(0.5 * (b[2] + b[3]));
                return;
            }
            case cg::SurfFillet: case cg::SurfRuled: {
                // 216 / 243: i32 n, knot vector (degree 5, standard multiplicities), P D1 D2 [n][m], box, tail
                const bool fillet = s.kind == cg::SurfFillet;
                const std::size_t m = fillet ? 10 : 6, n = p.empty() ? 0 : std::size_t(p[0]);
                if (n < 2) invalid("section surface knot count");
                need(1 + n + 3 * m * n + 4);
                const double* bx = p.data() + 1 + n + 3 * m * n;
                // the reader takes a fillet's v range from its scale: v0 must be 0 (KERNEL_SPEC.md, kind 10)
                if (fillet && !(bx[2] == 0 && bx[3] > 0)) unsupported("fillet whose v range does not start at 0");
                Record& r = add(fillet ? 216 : 243, id);
                r.payload.i32(std::int32_t(n));
                put_knots(r.payload, hermite_knots(p.data() + 1, n, true));
                r.payload.f64s(p.data() + 1 + n, 3 * m * n + 4);
                if (fillet) {  // f64 rho, i32 1, f64 0, f64 rho, 3 bytes 0 (the V5R1x tail)
                    r.payload.f64(bx[3]);
                    r.payload.i32(1);
                    r.payload.f64(0);
                    r.payload.f64(bx[3]);
                    r.payload.zeros(3);
                } else {  // the values of v at A and at B
                    r.payload.f64(0);
                    r.payload.f64(1);
                }
                return;
            }
            default:
                unsupported("surface kind " + std::to_string(s.kind) + " (affine copies and bent planes have no varint-dialect class)");
        }
    }

    void pcurve(std::size_t i) {
        const auto& c = m_.pcurves[i];
        const std::uint32_t id = pcurve_ids_[i];
        const auto& p = c.p;
        auto r0 = range_[i];
        if (!(r0[1] >= r0[0])) r0 = {0, 1};
        const std::uint32_t on = surface_ids_[c.surface];
        switch (c.kind) {
            case cg::PcLine: {
                if (p.size() != 4) invalid("line p-curve values");
                Record& r = add(150, id);
                r.refs = {on};
                r.payload.f64s(p.data(), 4);
                r.payload.f64(r0[0]);
                r.payload.f64(r0[1]);
                return;
            }
            case cg::PcCircle: {
                if (p.size() != 4) invalid("circle p-curve values");
                Record& r = add(151, id);
                r.refs = {on};
                r.payload.f64(p[0]);
                r.payload.f64(p[1]);
                r.payload.i32(1);
                r.payload.i32(1);
                r.payload.f64(p[2]);
                r.payload.f64(r0[0]);
                r.payload.f64(r0[1]);
                r.payload.f64(p[3]);
                r.payload.f64(r0[0]);
                return;
            }
            case cg::PcHermite: {
                const std::size_t n = p.empty() ? 0 : std::size_t(p[0]);
                if (n < 2 || p.size() < 2 + 5 * n) invalid("Hermite p-curve values");
                const bool has2 = p[1 + 5 * n] != 0;
                if (p.size() != 2 + 5 * n + (has2 ? 2 * n : 0)) invalid("Hermite p-curve values");
                const Knots kv = hermite_knots(p.data() + 1, n, has2);
                Record& r = add(160, id);
                r.refs = {on};
                put_knots(r.payload, kv);
                r.payload.i16(std::int16_t(n));
                r.payload.i16(0);
                r.payload.f64s(p.data() + 1 + n, 4 * n);
                r.payload.i16(has2 ? 1 : 0);
                if (has2) r.payload.f64s(p.data() + 2 + 5 * n, 2 * n);
                r.payload.f64(kv.k.front());
                r.payload.f64(kv.k.back());
                return;
            }
            case cg::PcBSpline: {
                if (p.size() < 2) invalid("B-spline p-curve values");
                const int deg = int(p[0]);
                const std::size_t nk = std::size_t(p[1]);
                if (p.size() < 4 + nk) invalid("B-spline p-curve values");
                const std::size_t np = std::size_t(p[2 + nk]);
                if (p[3 + nk] != 0) unsupported("rational B-spline p-curve (CGM 170 is polynomial)");
                if (p.size() != 4 + nk + 2 * np || nk != np + std::size_t(deg) + 1) invalid("B-spline p-curve values");
                const Knots kv = compress(deg, p.data() + 2, nk);
                Record& r = add(170, id);
                r.refs = {on};
                r.payload.i16(0);
                put_knots(r.payload, kv);
                r.payload.f64s(p.data() + 4 + nk, 2 * np);
                r.payload.i16(1);
                r.payload.i16(std::int16_t(np - 1));
                for (double x : {0.0, kv.k.back() - kv.k.front(), 1.0, 0.0}) r.payload.f64(x);
                r.payload.u8(0);
                return;
            }
            case cg::PcHyperbola: {
                // 154: c X Y a b t0 t1 (80 bytes, as the reader requires)
                if (p.size() != 8) invalid("hyperbola p-curve values");
                Record& r = add(154, id);
                r.refs = {on};
                r.payload.f64s(p.data(), 8);
                r.payload.f64(r0[0]);
                r.payload.f64(r0[1]);
                return;
            }
            case cg::PcExpr: {
                // 155: t0 t1 a b, then the u and v items (i16 code, [i16 inputs, i16 0 for codes 1 and 4], values, children)
                if (p.size() < 4) invalid("expression p-curve values");
                Record& r = add(155, id);
                r.refs = {on};
                r.payload.f64s(p.data(), 4);
                std::size_t k = 4;
                expr(r.payload, p, k, 0);
                expr(r.payload, p, k, 0);
                if (k != p.size()) invalid("expression p-curve values");
                return;
            }
            default:
                unsupported("p-curve kind " + std::to_string(c.kind));
        }
    }

    // Point record: parameter t on curve `pc` (IR index) given through edge curve `ec` (record id).
    std::uint32_t point(std::uint32_t ec, std::size_t pc, double t) {
        const auto& c = m_.pcurves[pc];
        std::pair<std::int32_t, double> sp{1, t};
        if (c.kind == cg::PcHermite) {
            const std::size_t n = std::size_t(c.p[0]);
            sp = segment({c.p.begin() + 1, c.p.begin() + 1 + std::ptrdiff_t(n)}, t);
        } else if (c.kind == cg::PcBSpline) {
            sp = segment(compress(int(c.p[0]), c.p.data() + 2, std::size_t(c.p[1])).k, t);
        }
        Record& r = add(14);
        r.refs = {ec};
        r.payload.varint(1);
        r.payload.f64(sp.second);
        r.payload.i32(sp.first);
        return r.id;
    }

    void edges() {
        edge_coedges_.assign(m_.edges.size(), {});
        for (std::uint32_t c = 0; c < m_.coedges.size(); ++c) edge_coedges_[m_.coedges[c].edge].push_back(c);
        std::vector<std::vector<std::uint32_t>> at_vertex(m_.vertices.size());
        struct Pending { std::uint32_t ec, p0, p1; };
        std::vector<Pending> pend(m_.edges.size(), {0, 0, 0});
        for (std::size_t e = 0; e < m_.edges.size(); ++e) {
            const auto& uses = edge_coedges_[e];
            if (uses.empty()) continue;
            const auto& a = m_.coedges[uses[0]];
            std::vector<std::uint32_t> curves{a.pcurve};
            std::vector<const brep::Coedge*> maps;
            for (std::size_t j = 1; j < uses.size(); ++j) {
                const auto& b = m_.coedges[uses[j]];
                if (std::find(curves.begin(), curves.end(), b.pcurve) != curves.end()) {
                    if (b.pcurve == a.pcurve && (b.t0 != a.t0 || b.t1 != a.t1)) unsupported("edge whose coedges share a p-curve with different parameters");
                    continue;
                }
                curves.push_back(b.pcurve);
                maps.push_back(&b);
            }
            if (a.t0 == a.t1 && !maps.empty()) unsupported("degenerate edge (equal end parameters) shared by several p-curves");
            const double tol = m_.edges[e].tol;
            Record& r = add(192);
            for (std::uint32_t pc : curves) r.refs.push_back(pcurve_ids_[pc]);
            Payload& p = r.payload;
            if (maps.empty()) {
                p.varint(1);
                p.i16(0);
                for (double x : {a.t0, a.t1, tol}) p.f64(x);
            } else {
                p.varint(std::uint32_t(maps.size()));
                for (const brep::Coedge* b : maps) {
                    p.i16(2);
                    for (double x : {a.t0, a.t1, tol, b->t0, b->t1}) p.f64(x);
                }
                for (double x : {a.t0, a.t1, tol}) p.f64(x);
            }
            p.zeros(4);
            const std::uint32_t ec = r.id;
            pend[e] = {ec, point(ec, a.pcurve, a.t0), point(ec, a.pcurve, a.t1)};
            at_vertex[m_.edges[e].v0].push_back(pend[e].p0);
            at_vertex[m_.edges[e].v1].push_back(pend[e].p1);
        }
        std::vector<std::uint32_t> vertex_ids(m_.vertices.size(), 0);
        for (std::size_t v = 0; v < m_.vertices.size(); ++v) {
            if (at_vertex[v].empty()) continue;
            Record& macro = add(13);
            macro.refs = at_vertex[v];
            const std::uint32_t mid = macro.id;
            Record& r = add(510);
            r.refs = {mid};
            r.payload.u8(0);
            vertex_ids[v] = r.id;
        }
        edge_ids_.assign(m_.edges.size(), 0);
        for (std::size_t e = 0; e < m_.edges.size(); ++e) {
            if (!pend[e].ec) continue;
            Record& r = add(511);
            r.refs = {pend[e].ec, vertex_ids[m_.edges[e].v0], vertex_ids[m_.edges[e].v1], pend[e].p0, pend[e].p1};
            r.payload.u8(0x21);
            edge_ids_[e] = r.id;
        }
    }

    std::uint32_t face(std::size_t f) {
        const auto& fc = m_.faces[f];
        std::vector<std::uint32_t> loops;
        for (std::uint32_t l = fc.first_loop; l < fc.first_loop + fc.loops; ++l) {
            const auto& lp = m_.loops[l];
            Record& r = add(521);
            Payload& p = r.payload;
            p.varint(lp.count);
            p.i16(1);
            p.i16(1);
            for (std::uint32_t j = 0; j < lp.count; ++j) {
                const auto& c = m_.coedges[lp.first + j];
                r.refs.push_back(pcurve_ids_[c.pcurve]);
                r.refs.push_back(edge_ids_[c.edge]);
                p.i16(j == 0 ? -1 : 1);
                p.i16(c.sense < 0 ? -1 : 1);
                p.i16(1);
            }
            r.refs.push_back(surface_ids_[fc.surface]);
            p.i16(1);
            p.i16(0);
            loops.push_back(r.id);
        }
        Record& r = add(512);
        r.refs.push_back(surface_ids_[fc.surface]);
        r.refs.insert(r.refs.end(), loops.begin(), loops.end());
        r.payload.i16(fc.sense < 0 ? -1 : 1);
        return r.id;
    }
};

}  // namespace

CgmModel cgm_records(const brep::Model& model) { return Writer(model).run(); }

}  // namespace cadcore::enc::catpart
