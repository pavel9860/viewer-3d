#include "support/cgm_ir.hpp"

#include <array>
#include <cmath>
#include <cstring>
#include <map>

namespace testsupport {

using namespace cadcore::formats::catia::cgm;

namespace {

// Sequential little-endian reader that reports instead of throwing.
class Reader {
public:
    explicit Reader(const std::vector<std::uint8_t>& b) : b_(b) {}
    bool u32(std::uint32_t& v) { return take(&v, 4); }
    bool i32(std::int32_t& v) { return take(&v, 4); }
    bool f64(double& v) { return take(&v, 8); }
    bool skip_text(std::uint32_t n, std::string& out) {
        if (b_.size() - pos_ < n) return false;
        out.assign(reinterpret_cast<const char*>(b_.data() + pos_), n);
        pos_ += n;
        return true;
    }
    std::size_t left() const { return b_.size() - pos_; }
    std::size_t pos() const { return pos_; }

private:
    bool take(void* p, std::size_t n) {
        if (b_.size() - pos_ < n) return false;
        std::memcpy(p, b_.data() + pos_, n);  // x86-64 / arm64: the IR is little-endian
        pos_ += n;
        return true;
    }
    const std::vector<std::uint8_t>& b_;
    std::size_t pos_ = 0;
};

std::string at(const char* table, std::size_t i, const std::string& what) { return std::string(table) + "[" + std::to_string(i) + "]: " + what; }

}  // namespace

std::string validate_serialized_ir(const std::vector<std::uint8_t>& bytes, const Ir& ir) {
    static const std::uint8_t magic[8] = {'C', 'G', 'M', 'I', 'R', 0, 0, 2};
    if (bytes.size() < 8 + 40) return "shorter than the header";
    if (std::memcmp(bytes.data(), magic, 8) != 0) return "magic is not CGMIR 0 0 2";
    Reader r(bytes);
    for (int i = 0; i < 2; ++i) { std::uint32_t skip; r.u32(skip); }  // the magic as two words
    const std::size_t want[10] = {ir.surfaces.size(), ir.pcurves.size(), ir.vertices.size(), ir.edges.size(), ir.coedges.size(),
                                  ir.loops.size(), ir.faces.size(), ir.shells.size(), ir.bodies.size(), ir.skipped.size()};
    static const char* names[10] = {"surfaces", "pcurves", "vertices", "edges", "coedges", "loops", "faces", "shells", "bodies", "skipped"};
    std::uint32_t n[10];
    for (int i = 0; i < 10; ++i) {
        if (!r.u32(n[i])) return "truncated header";
        if (n[i] != want[i]) return std::string("header count of ") + names[i] + ": " + std::to_string(n[i]) + ", the model has " + std::to_string(want[i]);
    }
    auto finite = [](double d) { return std::isfinite(d); };
    for (std::size_t i = 0; i < n[0]; ++i) {
        std::uint32_t kind, id, len;
        if (!r.u32(kind) || !r.u32(id) || !r.u32(len)) return at("surfaces", i, "truncated record head");
        if (kind < SurfPlane || kind > SurfBent) return at("surfaces", i, "kind " + std::to_string(kind) + " is not a known surface kind");
        const Ir::Surface& s = ir.surfaces[i];
        if (std::size_t(len) * 8 > r.left()) return at("surfaces", i, "length " + std::to_string(len) + " exceeds the remaining bytes");
        if (kind != s.kind || id != s.id || len != s.p.size()) return at("surfaces", i, "head differs from the model");
        for (std::uint32_t k = 0; k < len; ++k) {
            double d;
            if (!r.f64(d)) return "truncated parameters";
            if (!(d == s.p[k] || (std::isnan(d) && std::isnan(s.p[k])))) return at("surfaces", i, "parameter " + std::to_string(k) + " differs from the model");
        }
    }
    for (std::size_t i = 0; i < n[1]; ++i) {
        std::uint32_t kind, surface, id, len;
        if (!r.u32(kind) || !r.u32(surface) || !r.u32(id) || !r.u32(len)) return at("pcurves", i, "truncated record head");
        if (kind < PcLine || kind > PcExpr) return at("pcurves", i, "kind " + std::to_string(kind) + " is not a known p-curve kind");
        if (surface >= n[0]) return at("pcurves", i, "surface index out of range");
        const Ir::PCurve& c = ir.pcurves[i];
        if (std::size_t(len) * 8 > r.left()) return at("pcurves", i, "length exceeds the remaining bytes");
        if (kind != c.kind || surface != c.surface || id != c.id || len != c.p.size()) return at("pcurves", i, "head differs from the model");
        for (std::uint32_t k = 0; k < len; ++k) {
            double d;
            if (!r.f64(d)) return "truncated parameters";
            if (!(d == c.p[k] || (std::isnan(d) && std::isnan(c.p[k])))) return at("pcurves", i, "parameter " + std::to_string(k) + " differs from the model");
        }
    }
    for (std::size_t i = 0; i < n[3]; ++i) {
        std::uint32_t v0, v1, id;
        if (!r.u32(v0) || !r.u32(v1) || !r.u32(id)) return at("edges", i, "truncated");
        if (v0 >= n[2] || v1 >= n[2]) return at("edges", i, "vertex index out of range");
        const Ir::Edge& e = ir.edges[i];
        if (v0 != e.v0 || v1 != e.v1 || id != e.id) return at("edges", i, "differs from the model");
    }
    for (std::size_t i = 0; i < n[4]; ++i) {
        std::uint32_t pcurve, edge, reserved;
        std::int32_t sense;
        double t0, t1;
        if (!r.u32(pcurve) || !r.u32(edge) || !r.i32(sense) || !r.u32(reserved) || !r.f64(t0) || !r.f64(t1)) return at("coedges", i, "truncated");
        if (pcurve >= n[1]) return at("coedges", i, "p-curve index out of range");
        if (edge >= n[3]) return at("coedges", i, "edge index out of range");
        if (sense != 1 && sense != -1) return at("coedges", i, "sense is not +-1");
        if (reserved != 0) return at("coedges", i, "reserved field is not 0");
        if (!finite(t0) || !finite(t1)) return at("coedges", i, "range is not finite");
        const Ir::Coedge& c = ir.coedges[i];
        if (pcurve != c.pcurve || edge != c.edge || sense != c.sense || t0 != c.t0 || t1 != c.t1) return at("coedges", i, "differs from the model");
    }
    for (std::size_t i = 0; i < n[5]; ++i) {
        std::uint32_t first, count;
        if (!r.u32(first) || !r.u32(count)) return at("loops", i, "truncated");
        if (std::uint64_t(first) + count > n[4]) return at("loops", i, "coedge range out of range");
        if (first != ir.loops[i].first || count != ir.loops[i].count) return at("loops", i, "differs from the model");
    }
    for (std::size_t i = 0; i < n[6]; ++i) {
        std::uint32_t surface, first_loop, loops, id;
        std::int32_t sense;
        if (!r.u32(surface) || !r.i32(sense) || !r.u32(first_loop) || !r.u32(loops) || !r.u32(id)) return at("faces", i, "truncated");
        if (surface >= n[0]) return at("faces", i, "surface index out of range");
        if (sense != 1 && sense != -1) return at("faces", i, "sense is not +-1");
        if (std::uint64_t(first_loop) + loops > n[5]) return at("faces", i, "loop range out of range");
        const Ir::Face& f = ir.faces[i];
        if (surface != f.surface || sense != f.sense || first_loop != f.first_loop || loops != f.loops || id != f.id) return at("faces", i, "differs from the model");
    }
    for (std::size_t i = 0; i < n[7]; ++i) {
        std::uint32_t id, solid, count;
        if (!r.u32(id) || !r.u32(solid) || !r.u32(count)) return at("shells", i, "truncated record head");
        if (solid > 1) return at("shells", i, "solid flag is not 0 or 1");
        if (std::size_t(count) * 8 > r.left()) return at("shells", i, "face count exceeds the remaining bytes");
        const Ir::Shell& s = ir.shells[i];
        if (id != s.id || solid != (s.solid ? 1u : 0u) || count != s.faces.size()) return at("shells", i, "head differs from the model");
        for (std::uint32_t k = 0; k < count; ++k) {
            std::uint32_t face;
            std::int32_t sense;
            r.u32(face);
            r.i32(sense);
            if (face >= n[6]) return at("shells", i, "face index out of range");
            if (sense != 1 && sense != -1) return at("shells", i, "sense is not +-1");
            if (face != s.faces[k] || sense != s.senses[k]) return at("shells", i, "face entry differs from the model");
        }
    }
    for (std::size_t i = 0; i < n[8]; ++i) {
        std::uint32_t id, flags, count;
        if (!r.u32(id) || !r.u32(flags) || !r.u32(count)) return at("bodies", i, "truncated record head");
        if (std::size_t(count) * 4 > r.left()) return at("bodies", i, "shell count exceeds the remaining bytes");
        const Ir::Body& b = ir.bodies[i];
        if (id != b.id || flags != b.flags || count != b.shells.size()) return at("bodies", i, "head differs from the model");
        for (std::uint32_t k = 0; k < count; ++k) {
            std::uint32_t shell;
            r.u32(shell);
            if (shell >= n[7]) return at("bodies", i, "shell index out of range");
            if (shell != b.shells[k]) return at("bodies", i, "shell differs from the model");
        }
    }
    for (std::size_t i = 0; i < n[9]; ++i) {
        std::uint32_t id, type, len;
        std::string why;
        if (!r.u32(id) || !r.u32(type) || !r.u32(len) || !r.skip_text(len, why)) return at("skipped", i, "truncated");
        if (id != ir.skipped[i].id || type != ir.skipped[i].type || why != ir.skipped[i].why) return at("skipped", i, "differs from the model");
    }
    // the optional tolerance section: every edge with tol > 0, increasing, and nothing after it
    std::size_t toleranced = 0;
    for (const auto& e : ir.edges) toleranced += e.tol > 0;
    if (toleranced == 0) return r.left() != 0 ? std::to_string(r.left()) + " bytes after the last record" : std::string();
    std::uint32_t rows;
    if (r.left() < 4 || !r.u32(rows) || rows != 0x534c4f54u) return "tolerance section missing";  // "TOLS"
    if (!r.u32(rows) || rows != toleranced) return "tolerance row count differs from the model";
    for (std::size_t i = 0; i < ir.edges.size(); ++i) {
        if (!(ir.edges[i].tol > 0)) continue;
        std::uint32_t e;
        double tol;
        if (!r.u32(e) || !r.f64(tol)) return "truncated tolerance section";
        if (e != i || tol != ir.edges[i].tol) return at("tolerances", i, "differs from the model");
    }
    if (r.left() != 0) return std::to_string(r.left()) + " bytes after the tolerance section";
    return {};
}

Ir synthetic_cube_ir() {
    Ir ir;
    ir.vertices.resize(8);  // vertex index = x + 2y + 4z of the unit cube
    // Faces by outward normal; corners counter-clockwise seen from outside, as (x, y, z) bits.
    const std::array<std::array<std::array<int, 3>, 4>, 6> faces = {{
        {{{0, 0, 0}, {0, 1, 0}, {1, 1, 0}, {1, 0, 0}}},  // -z
        {{{0, 0, 1}, {1, 0, 1}, {1, 1, 1}, {0, 1, 1}}},  // +z
        {{{0, 0, 0}, {1, 0, 0}, {1, 0, 1}, {0, 0, 1}}},  // -y
        {{{0, 1, 0}, {0, 1, 1}, {1, 1, 1}, {1, 1, 0}}},  // +y
        {{{0, 0, 0}, {0, 0, 1}, {0, 1, 1}, {0, 1, 0}}},  // -x
        {{{1, 0, 0}, {1, 1, 0}, {1, 1, 1}, {1, 0, 1}}},  // +x
    }};
    const double uv[4][2] = {{0, 0}, {1, 0}, {1, 1}, {0, 1}};  // corner i of the rectangle in the plane's (u, v)
    auto vertex = [](const std::array<int, 3>& c) { return std::uint32_t(c[0] + 2 * c[1] + 4 * c[2]); };
    std::map<std::pair<std::uint32_t, std::uint32_t>, std::uint32_t> edge_of;  // (low vertex, high vertex) -> edge
    for (std::uint32_t f = 0; f < 6; ++f) {
        const auto& c = faces[f];
        Ir::Surface plane;
        plane.kind = SurfPlane;
        plane.id = 100 + f;
        for (int k = 0; k < 3; ++k) plane.p.push_back(c[0][std::size_t(k)]);                     // o
        for (int k = 0; k < 3; ++k) plane.p.push_back(c[1][std::size_t(k)] - c[0][std::size_t(k)]);  // U
        for (int k = 0; k < 3; ++k) plane.p.push_back(c[3][std::size_t(k)] - c[0][std::size_t(k)]);  // V
        ir.surfaces.push_back(plane);
        Ir::Loop loop;
        loop.first = std::uint32_t(ir.coedges.size());
        loop.count = 4;
        for (std::size_t i = 0; i < 4; ++i) {
            const std::size_t j = (i + 1) % 4;
            const std::uint32_t a = vertex(c[i]), b = vertex(c[j]);
            const std::pair<std::uint32_t, std::uint32_t> key{std::min(a, b), std::max(a, b)};
            if (!edge_of.count(key)) {
                edge_of[key] = std::uint32_t(ir.edges.size());
                ir.edges.push_back({key.first, key.second, 200 + std::uint32_t(ir.edges.size())});
            }
            // The p-curve runs along the edge from its first vertex to its second, t in [0, 1]:
            // a line (o, d) in this face's (u, v).
            const std::size_t from = a == key.first ? i : j, to = a == key.first ? j : i;
            Ir::PCurve pc;
            pc.kind = PcLine;
            pc.surface = f;
            pc.id = 300 + std::uint32_t(ir.pcurves.size());
            pc.p = {uv[from][0], uv[from][1], uv[to][0] - uv[from][0], uv[to][1] - uv[from][1]};
            ir.coedges.push_back({std::uint32_t(ir.pcurves.size()), edge_of[key], a == key.first ? 1 : -1, 0.0, 1.0});  // sense: travel against / along the edge
            ir.pcurves.push_back(pc);
        }
        ir.loops.push_back(loop);
        ir.faces.push_back({f, 1, f, 1, 400 + f});
    }
    Ir::Shell shell;
    shell.id = 500;
    shell.solid = true;
    for (std::uint32_t f = 0; f < 6; ++f) {
        shell.faces.push_back(f);
        shell.senses.push_back(1);
    }
    ir.shells.push_back(shell);
    ir.bodies.push_back({600, 1, {0}});
    return ir;
}

}  // namespace testsupport
