#include "encode/catpart/ir_compare.hpp"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <map>

namespace cadcore::enc::catpart {
namespace {

bool near(double a, double b, double scale = 0) { return std::abs(a - b) <= 1e-13 * std::max({1.0, std::abs(a), std::abs(b), scale}); }
bool near(const std::vector<double>& a, const std::vector<double>& b) {
    if (a.size() != b.size()) return false;
    for (std::size_t i = 0; i < a.size(); ++i)
        if (!near(a[i], b[i])) return false;
    return true;
}

std::string num(double x) {
    char b[32];
    std::snprintf(b, sizeof b, "%.17g", x);
    return b;
}

bool same_surface(const brep::Model& a, std::size_t i, const brep::Model& b, std::size_t j, int depth);

// P-curves i of a and j of b: kind, values and their surfaces.
bool same_pcurve(const brep::Model& a, std::size_t i, const brep::Model& b, std::size_t j, int depth) {
    if (i >= a.pcurves.size() || j >= b.pcurves.size()) return false;
    const auto &x = a.pcurves[i], &y = b.pcurves[j];
    return x.kind == y.kind && near(x.p, y.p) && same_surface(a, x.surface, b, y.surface, depth + 1);
}

// Surfaces i of a and j of b: kind and values, following the indices some kinds hold (cgm_model.hpp): 7 extrusion's
// profile p-curve p[0], 8 offset's base p[0], 9 revolution's profile p-curve p[14] (form 1), 13 / 14 base p[0].
bool same_surface(const brep::Model& a, std::size_t i, const brep::Model& b, std::size_t j, int depth) {
    if (depth > 16 || i >= a.surfaces.size() || j >= b.surfaces.size()) return false;
    const auto &x = a.surfaces[i], &y = b.surfaces[j];
    if (x.kind != y.kind || x.p.size() != y.p.size()) return false;
    std::size_t ref = x.p.size();  // the index value, compared through the referenced entity
    bool pcurve = false;
    switch (x.kind) {
        case 7: ref = 0; pcurve = true; break;
        case 8: case 13: case 14: ref = 0; break;
        case 9: if (x.p.size() == 15 && x.p[13] == 1) { ref = 14; pcurve = true; } break;
        default: break;
    }
    for (std::size_t k = 0; k < x.p.size(); ++k)
        if (k != ref && !near(x.p[k], y.p[k])) return false;
    if (ref == x.p.size()) return true;
    const auto ri = std::size_t(x.p[ref]), rj = std::size_t(y.p[ref]);
    return pcurve ? same_pcurve(a, ri, b, rj, depth) : same_surface(a, ri, b, rj, depth + 1);
}

}  // namespace

// Compares two models face by face in shell order, with edges and vertices matched one to one; "" when equal.
std::string compare(const brep::Model& a, const brep::Model& b) {
    if (b.skipped.size() > a.skipped.size()) return "skipped on reading: " + b.skipped[a.skipped.size()].why;
    if (a.shells.size() != b.shells.size()) return "shell count";
    using Map = std::map<std::uint32_t, std::uint32_t>;
    Map edge[2], vertex[2];  // a -> b and b -> a
    auto bijective = [](Map (&m)[2], std::uint32_t x, std::uint32_t y) {
        const auto f = m[0].emplace(x, y).first, r = m[1].emplace(y, x).first;
        return f->second == y && r->second == x;
    };
    for (std::size_t s = 0; s < a.shells.size(); ++s) {
        const auto &sa = a.shells[s], &sb = b.shells[s];
        if (sa.solid != sb.solid || sa.faces.size() != sb.faces.size() || sa.senses != sb.senses) return "shell " + std::to_string(s) + (sa.solid != sb.solid ? ": solid flag" : sa.faces.size() != sb.faces.size() ? ": face count" : ": senses");
        for (std::size_t i = 0; i < sa.faces.size(); ++i) {
            const auto &fa = a.faces[sa.faces[i]], &fb = b.faces[sb.faces[i]];
            const std::string at = "shell " + std::to_string(s) + " face " + std::to_string(i) + ": ";
            if (!same_surface(a, fa.surface, b, fb.surface, 0)) return at + "surface";
            if (fa.sense != fb.sense || fa.loops != fb.loops) return at + "sense or loop count";
            for (std::uint32_t l = 0; l < fa.loops; ++l) {
                const auto &la = a.loops[fa.first_loop + l], &lb = b.loops[fb.first_loop + l];
                if (la.count != lb.count) return at + "loop size";
                for (std::uint32_t c = 0; c < la.count; ++c) {
                    const auto &ca = a.coedges[la.first + c], &cb = b.coedges[lb.first + c];
                    const std::string ce = at + "coedge " + std::to_string(c) + ": ";
                    if (!same_pcurve(a, ca.pcurve, b, cb.pcurve, 0)) return ce + "p-curve";
                    // a coedge's parameters come back through an edge curve's affine map: round-off relative to the range's magnitude
                    const double scale = std::max(std::abs(ca.t0), std::abs(ca.t1));
                    if (ca.sense != cb.sense || !near(ca.t0, cb.t0, scale) || !near(ca.t1, cb.t1, scale)) return ce + "sense or range (" + std::to_string(ca.sense) + " " + num(ca.t0) + " " + num(ca.t1) + " vs " + std::to_string(cb.sense) + " " + num(cb.t0) + " " + num(cb.t1) + ")";
                    const auto &ea = a.edges[ca.edge], &eb = b.edges[cb.edge];
                    if (!bijective(edge, ca.edge, cb.edge) || !bijective(vertex, ea.v0, eb.v0) || !bijective(vertex, ea.v1, eb.v1)) return ce + "topology";
                    if (!near(ea.tol, eb.tol)) return ce + "edge tolerance";
                }
            }
        }
    }
    if (a.bodies.size() != b.bodies.size()) return "body count";
    for (std::size_t i = 0; i < a.bodies.size(); ++i)
        if (a.bodies[i].shells != b.bodies[i].shells) return "body shells";
    return "";
}


}  // namespace cadcore::enc::catpart
