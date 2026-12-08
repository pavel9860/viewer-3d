// brep::Model: the CGMIR v2 binary form (encode / decode_binary) and decode_brep for CATIA parts.
//
// Layout (little-endian), the contract the Rust kernel reads (formats/catia/cgm_model.hpp):
//   "CGMIR\0\0\2", u32 surfaces pcurves vertices edges coedges loops faces shells bodies skipped,
//   surfaces { u32 kind id n, f64[n] }, pcurves { u32 kind surface id n, f64[n] },
//   edges { u32 v0 v1 id }, coedges { u32 pcurve edge, i32 sense, u32 0, f64 t0 t1 },
//   loops { u32 first count }, faces { u32 surface, i32 sense, u32 first_loop loops id },
//   shells { u32 id solid n, n x (u32 face, i32 sense) }, bodies { u32 id flags n, u32 shell[n] },
//   skipped { u32 id type n, char[n] },
//   ["TOLS", u32 n, n x { u32 edge, f64 tol }]: the edges with tol > 0, increasing; absent when there are none.
// Not in the binary form: Model::warnings, Model::unit_to_mm, Body::node (they stay on the Model).
// v3 (3D geometry) is not implemented: encode throws EncodeError(Unsupported) for a model that needs it, and
// decode_binary throws DecodeError(Unsupported) for a v3 file.
#include <algorithm>
#include <cctype>
#include <cmath>
#include <cstring>

#include "cadcore/brep.hpp"
#include "cadcore/encode.hpp"
#include "formats/catia/cgm.hpp"
#include "formats/catia/cgm_model.hpp"

namespace cadcore::brep {
namespace {

constexpr std::uint32_t kMaxVertices = 1u << 24;  // vertices carry no bytes in v2; a count above this is not a model of this corpus
constexpr std::uint8_t kMagic[8] = {'C', 'G', 'M', 'I', 'R', 0, 0, 2};

[[noreturn]] void invalid(const std::string& what) { throw EncodeError(EncodeErrorCode::InvalidScene, "B-rep model: " + what); }

struct Out {
    std::vector<std::uint8_t> b;
    void u32(std::uint32_t v) { for (int i = 0; i < 4; ++i) b.push_back(std::uint8_t(v >> (8 * i))); }
    void i32(std::int32_t v) { u32(std::uint32_t(v)); }
    void f64(double d) { std::uint64_t v; std::memcpy(&v, &d, 8); for (int i = 0; i < 8; ++i) b.push_back(std::uint8_t(v >> (8 * i))); }
};

std::uint32_t count(std::size_t n, const char* what) {
    if (n > 0xfffffffeu) invalid(std::string("too many ") + what);
    return std::uint32_t(n);
}

// Every index the binary form stores must point into its table: a model that fails here would not read back.
void check(const Model& m) {
    if (m.version != 2 || !m.curves.empty()) throw EncodeError(EncodeErrorCode::Unsupported, "B-rep model with 3D geometry (CGMIR v3) cannot be written: only v2 is implemented");
    if (m.vertices.size() > kMaxVertices) invalid("more than " + std::to_string(kMaxVertices) + " vertices");
    for (const Edge& e : m.edges) {
        if (e.curve != kNone) throw EncodeError(EncodeErrorCode::Unsupported, "B-rep edge with a 3D curve (CGMIR v3) cannot be written: only v2 is implemented");
        if (e.v0 >= m.vertices.size() || e.v1 >= m.vertices.size()) invalid("edge vertex index out of range");
        if (!(std::isfinite(e.tol) && e.tol >= 0)) invalid("edge tolerance is not a finite length");
    }
    for (const PCurve& p : m.pcurves) if (p.surface >= m.surfaces.size()) invalid("p-curve surface index out of range");
    for (const Coedge& c : m.coedges) {
        if (c.pcurve == kNone) throw EncodeError(EncodeErrorCode::Unsupported, "B-rep coedge without a p-curve (CGMIR v3) cannot be written: only v2 is implemented");
        if (c.pcurve >= m.pcurves.size() || c.edge >= m.edges.size()) invalid("coedge index out of range");
        if (c.sense != 1 && c.sense != -1) invalid("coedge sense is not +-1");
    }
    for (const Loop& l : m.loops) if (std::uint64_t(l.first) + l.count > m.coedges.size()) invalid("loop range out of range");
    for (const Face& f : m.faces) {
        if (f.surface >= m.surfaces.size() || std::uint64_t(f.first_loop) + f.loops > m.loops.size()) invalid("face index out of range");
        if (f.sense != 1 && f.sense != -1) invalid("face sense is not +-1");
    }
    for (const Shell& s : m.shells) {
        if (s.faces.size() != s.senses.size()) invalid("shell faces and senses differ in length");
        for (std::size_t i = 0; i < s.faces.size(); ++i) {
            if (s.faces[i] >= m.faces.size()) invalid("shell face index out of range");
            if (s.senses[i] != 1 && s.senses[i] != -1) invalid("shell sense is not +-1");
        }
    }
    for (const Body& b : m.bodies) for (std::uint32_t s : b.shells) if (s >= m.shells.size()) invalid("body shell index out of range");
}

// Bounds-checked reader of the binary form: a count is checked against the bytes left before anything is allocated.
class In {
public:
    explicit In(ByteView v) : r_(v) {}
    std::uint32_t u32() { return r_.u32le(); }
    std::int32_t i32() { return std::int32_t(r_.u32le()); }
    double f64() { return r_.f64le(); }
    std::size_t at() const { return r_.pos(); }
    std::size_t left() const { return r_.remaining(); }
    // n records of `each` bytes must fit in what is left
    std::size_t table(std::uint32_t n, std::size_t each, const char* what) const {
        if (std::uint64_t(n) * each > left()) fail(ErrorCode::Malformed, std::string("CGMIR: ") + what + " count " + std::to_string(n) + " exceeds the remaining bytes", at());
        return n;
    }
    const std::uint8_t* bytes(std::size_t n) { return r_.bytes(n); }

private:
    Reader r_;
};

[[noreturn]] void bad(const std::string& what, std::size_t at) { fail(ErrorCode::Malformed, "CGMIR: " + what, at); }

std::string lower_extension(std::string_view filename) {
    const std::size_t dot = filename.rfind('.');
    std::string e = dot == std::string_view::npos ? "" : std::string(filename.substr(dot + 1));
    std::transform(e.begin(), e.end(), e.begin(), [](unsigned char c) { return char(std::tolower(c)); });
    return e;
}

}  // namespace

std::vector<std::uint8_t> encode(const Model& m) {
    check(m);
    Out o;
    o.b.assign(kMagic, kMagic + 8);
    for (std::uint32_t n : {count(m.surfaces.size(), "surfaces"), count(m.pcurves.size(), "p-curves"), count(m.vertices.size(), "vertices"), count(m.edges.size(), "edges"),
                            count(m.coedges.size(), "coedges"), count(m.loops.size(), "loops"), count(m.faces.size(), "faces"), count(m.shells.size(), "shells"),
                            count(m.bodies.size(), "bodies"), count(m.skipped.size(), "skipped records")})
        o.u32(n);
    for (const auto& s : m.surfaces) { o.u32(s.kind); o.u32(s.id); o.u32(count(s.p.size(), "surface parameters")); for (double d : s.p) o.f64(d); }
    for (const auto& c : m.pcurves) { o.u32(c.kind); o.u32(c.surface); o.u32(c.id); o.u32(count(c.p.size(), "p-curve parameters")); for (double d : c.p) o.f64(d); }
    for (const auto& e : m.edges) { o.u32(e.v0); o.u32(e.v1); o.u32(e.id); }
    for (const auto& c : m.coedges) { o.u32(c.pcurve); o.u32(c.edge); o.i32(c.sense); o.u32(0); o.f64(c.t0); o.f64(c.t1); }
    for (const auto& l : m.loops) { o.u32(l.first); o.u32(l.count); }
    for (const auto& f : m.faces) { o.u32(f.surface); o.i32(f.sense); o.u32(f.first_loop); o.u32(f.loops); o.u32(f.id); }
    for (const auto& s : m.shells) { o.u32(s.id); o.u32(s.solid ? 1u : 0u); o.u32(count(s.faces.size(), "shell faces")); for (std::size_t i = 0; i < s.faces.size(); ++i) { o.u32(s.faces[i]); o.i32(s.senses[i]); } }
    for (const auto& b : m.bodies) { o.u32(b.id); o.u32(b.flags); o.u32(count(b.shells.size(), "body shells")); for (auto i : b.shells) o.u32(i); }
    for (const auto& k : m.skipped) { o.u32(k.id); o.u32(k.type); o.u32(count(k.why.size(), "skip reason bytes")); o.b.insert(o.b.end(), k.why.begin(), k.why.end()); }
    const auto toleranced = std::count_if(m.edges.begin(), m.edges.end(), [](const Edge& e) { return e.tol > 0; });
    if (toleranced != 0) {
        o.b.insert(o.b.end(), {'T', 'O', 'L', 'S'});
        o.u32(count(std::size_t(toleranced), "edge tolerances"));
        for (std::size_t i = 0; i < m.edges.size(); ++i)
            if (m.edges[i].tol > 0) { o.u32(std::uint32_t(i)); o.f64(m.edges[i].tol); }
    }
    return o.b;
}

Model decode_binary(ByteView bytes) {
    if (bytes.size < 8 || std::memcmp(bytes.data, kMagic, 7) != 0) fail(ErrorCode::UnknownFormat, "not a CGMIR file (magic)", 0);
    if (bytes[7] == 3) fail(ErrorCode::Unsupported, "CGMIR v3 (3D geometry) is not implemented: only v2 is read", 7);
    if (bytes[7] != 2) fail(ErrorCode::Unsupported, "CGMIR version " + std::to_string(bytes[7]) + " is unknown: only v2 is read", 7);
    In in(ByteView(bytes.data, bytes.size));
    in.bytes(8);
    std::uint32_t n[10];
    for (auto& x : n) x = in.u32();
    Model m;
    m.version = 2;
    // each table's count is checked against the bytes left, with the smallest record of that table
    m.surfaces.resize(in.table(n[0], 12, "surfaces"));
    m.pcurves.resize(in.table(n[1], 16, "p-curves"));
    // vertices are a count only (no bytes follow), so the count itself is bounded
    if (n[2] > kMaxVertices) bad("vertex count " + std::to_string(n[2]) + " is out of range", in.at());
    m.vertices.resize(n[2]);
    m.edges.resize(in.table(n[3], 12, "edges"));
    m.coedges.resize(in.table(n[4], 32, "coedges"));
    m.loops.resize(in.table(n[5], 8, "loops"));
    m.faces.resize(in.table(n[6], 20, "faces"));
    m.shells.resize(in.table(n[7], 12, "shells"));
    m.bodies.resize(in.table(n[8], 12, "bodies"));
    m.skipped.resize(in.table(n[9], 12, "skipped records"));
    const auto parameters = [&](std::vector<double>& p, const char* what, std::size_t i) {
        const std::uint32_t len = in.u32();
        if (std::uint64_t(len) * 8 > in.left()) bad(what + std::to_string(i) + " parameter count exceeds the remaining bytes", in.at());
        p.resize(len);
        for (double& d : p) d = in.f64();
    };
    for (std::size_t i = 0; i < m.surfaces.size(); ++i) {
        auto& s = m.surfaces[i];
        s.kind = in.u32(); s.id = in.u32();
        parameters(s.p, "surface ", i);
    }
    for (std::size_t i = 0; i < m.pcurves.size(); ++i) {
        auto& c = m.pcurves[i];
        c.kind = in.u32(); c.surface = in.u32(); c.id = in.u32();
        if (c.surface >= m.surfaces.size()) bad("p-curve " + std::to_string(i) + " surface index out of range", in.at());
        parameters(c.p, "p-curve ", i);
    }
    for (std::size_t i = 0; i < m.edges.size(); ++i) {
        auto& e = m.edges[i];
        e.v0 = in.u32(); e.v1 = in.u32(); e.id = in.u32();
        if (e.v0 >= n[2] || e.v1 >= n[2]) bad("edge " + std::to_string(i) + " vertex index out of range", in.at());
    }
    for (std::size_t i = 0; i < m.coedges.size(); ++i) {
        auto& c = m.coedges[i];
        c.pcurve = in.u32(); c.edge = in.u32(); c.sense = in.i32();
        if (in.u32() != 0) bad("coedge " + std::to_string(i) + " reserved field is not 0", in.at());
        c.t0 = in.f64(); c.t1 = in.f64();
        if (c.pcurve >= m.pcurves.size() || c.edge >= m.edges.size()) bad("coedge " + std::to_string(i) + " index out of range", in.at());
        if (c.sense != 1 && c.sense != -1) bad("coedge " + std::to_string(i) + " sense is not +-1", in.at());
    }
    for (std::size_t i = 0; i < m.loops.size(); ++i) {
        auto& l = m.loops[i];
        l.first = in.u32(); l.count = in.u32();
        if (std::uint64_t(l.first) + l.count > m.coedges.size()) bad("loop " + std::to_string(i) + " range out of range", in.at());
    }
    for (std::size_t i = 0; i < m.faces.size(); ++i) {
        auto& f = m.faces[i];
        f.surface = in.u32(); f.sense = in.i32(); f.first_loop = in.u32(); f.loops = in.u32(); f.id = in.u32();
        if (f.surface >= m.surfaces.size() || std::uint64_t(f.first_loop) + f.loops > m.loops.size()) bad("face " + std::to_string(i) + " index out of range", in.at());
        if (f.sense != 1 && f.sense != -1) bad("face " + std::to_string(i) + " sense is not +-1", in.at());
    }
    for (std::size_t i = 0; i < m.shells.size(); ++i) {
        auto& s = m.shells[i];
        s.id = in.u32();
        const std::uint32_t solid = in.u32();
        if (solid > 1) bad("shell " + std::to_string(i) + " solid flag is not 0 or 1", in.at());
        s.solid = solid == 1;
        const std::uint32_t len = in.u32();
        if (std::uint64_t(len) * 8 > in.left()) bad("shell " + std::to_string(i) + " face count exceeds the remaining bytes", in.at());
        s.faces.resize(len); s.senses.resize(len);
        for (std::uint32_t k = 0; k < len; ++k) {
            s.faces[k] = in.u32(); s.senses[k] = in.i32();
            if (s.faces[k] >= m.faces.size()) bad("shell " + std::to_string(i) + " face index out of range", in.at());
            if (s.senses[k] != 1 && s.senses[k] != -1) bad("shell " + std::to_string(i) + " sense is not +-1", in.at());
        }
    }
    for (std::size_t i = 0; i < m.bodies.size(); ++i) {
        auto& b = m.bodies[i];
        b.id = in.u32(); b.flags = in.u32();
        const std::uint32_t len = in.u32();
        if (std::uint64_t(len) * 4 > in.left()) bad("body " + std::to_string(i) + " shell count exceeds the remaining bytes", in.at());
        b.shells.resize(len);
        for (auto& s : b.shells) {
            s = in.u32();
            if (s >= m.shells.size()) bad("body " + std::to_string(i) + " shell index out of range", in.at());
        }
    }
    for (std::size_t i = 0; i < m.skipped.size(); ++i) {
        auto& k = m.skipped[i];
        k.id = in.u32(); k.type = in.u32();
        const std::uint32_t len = in.u32();
        if (len > in.left()) bad("skipped record " + std::to_string(i) + " text exceeds the remaining bytes", in.at());
        const std::uint8_t* t = in.bytes(len);
        k.why.assign(reinterpret_cast<const char*>(t), len);
    }
    if (in.left() != 0) {
        if (in.left() < 4 || std::memcmp(in.bytes(4), "TOLS", 4) != 0) bad(std::to_string(in.left()) + " bytes after the last record", in.at());
        const std::uint32_t rows = in.u32();
        if (std::uint64_t(rows) * 12 != in.left()) bad("tolerance section of " + std::to_string(rows) + " rows does not fill the remaining bytes", in.at());
        std::int64_t last = -1;
        for (std::uint32_t k = 0; k < rows; ++k) {
            const std::uint32_t e = in.u32();
            const double tol = in.f64();
            if (e >= m.edges.size() || std::int64_t(e) <= last) bad("tolerance edge out of range or not increasing", in.at());
            if (!(std::isfinite(tol) && tol >= 0)) bad("tolerance is not a finite length", in.at());
            m.edges[e].tol = tol;
            last = e;
        }
    }
    return m;
}

Model decode_brep(ByteView data, std::string_view filename, const DecodeOptions& options) {
    (void)options;
    namespace cgm = formats::catia::cgm;
    const std::string ext = lower_extension(filename);
    if (ext == "cgmir") return decode_binary(data);
    const bool catia = ext == "catpart" || ext == "catproduct" || data.starts_with("V5_CFV");
    if (!catia) fail(ErrorCode::Unsupported, "no exact-geometry decoder for this file (" + (ext.empty() ? std::string("no extension") : "." + ext) + ")");
    const cgm::StreamLookup found = cgm::locate_stream(data);
    if (!found.data) {
        // a V5 store that holds no CGMGeom stream has no B-rep content: an empty model that says why
        if (!data.starts_with("V5_CFV")) fail(ErrorCode::UnknownFormat, "no exact B-rep: " + found.why, 0);
        Model empty;
        empty.warnings.push_back({"no exact B-rep: " + found.why, 0, 0});
        return empty;
    }
    const cgm::Stream stream = cgm::frame(ByteView(found.data->data(), found.data->size()));
    std::vector<std::vector<std::uint32_t>> shown;
    std::string shown_error;
    try { shown = cgm::see_body_lists(data); } catch (const DecodeError& e) { shown_error = e.what(); }
    Model m = cgm::decode(stream, shown, {});
    if (!shown_error.empty()) m.warnings.push_back({"CATSeeBodyCont lists not read (bodies are not marked as shown): " + shown_error, 0, 0});
    return m;
}

}  // namespace cadcore::brep
