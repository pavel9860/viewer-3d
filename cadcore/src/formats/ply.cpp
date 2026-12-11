// PLY — ascii, binary_little_endian, binary_big_endian.
//
// Header: "ply", "format <kind> 1.0", then elements with scalar or list
// properties of type (u)int8/16/32, float32/64 (and their alias names).
// Used: vertex.{x,y,z,nx,ny,nz,red,green,blue,alpha} (u8 or float colours),
// face.{vertex_indices|vertex_index} (polygons, fan-triangulated),
// face.{red,green,blue,alpha}, edge.{vertex1,vertex2,red,green,blue,alpha}. Every other element and
// property is skipped by size, so unknown content never breaks decoding.
#include <array>
#include <bit>
#include <cstring>
#include <string>
#include <vector>

#include <algorithm>
#include <functional>

#include "core/parallel.hpp"
#include "core/text.hpp"
#include "formats/registry.hpp"

namespace cadcore::formats {
namespace {

enum class T : std::uint8_t { I8, U8, I16, U16, I32, U32, F32, F64 };

bool type_of(std::string_view s, T& t) {
    static const std::pair<std::string_view, T> names[] = {
        {"char", T::I8}, {"int8", T::I8}, {"uchar", T::U8}, {"uint8", T::U8}, {"short", T::I16}, {"int16", T::I16},
        {"ushort", T::U16}, {"uint16", T::U16}, {"int", T::I32}, {"int32", T::I32}, {"uint", T::U32}, {"uint32", T::U32},
        {"float", T::F32}, {"float32", T::F32}, {"double", T::F64}, {"float64", T::F64}};
    for (auto& [n, v] : names)
        if (n == s) { t = v; return true; }
    return false;
}
std::size_t size_of(T t) { return t == T::I8 || t == T::U8 ? 1 : t == T::I16 || t == T::U16 ? 2 : t == T::F64 ? 8 : 4; }

struct Property {
    std::string name;
    bool list = false;
    T count_type = T::U8;
    T type = T::F32;
};
struct Element {
    std::string name;
    std::uint64_t count = 0;
    std::vector<Property> props;
};
enum class Enc { Ascii, LE, BE };

int sniff(ByteView d, std::string_view ext) {
    if (d.starts_with("ply\n") || d.starts_with("ply\r")) return 2;
    return ext == "ply" ? 1 : 0;
}

// Reads one value of type t, as double, in the file's encoding.
class ValueReader {
public:
    ValueReader(ByteView d, std::size_t pos, Enc e) : r_(d, pos), c_(d.text().substr(pos), pos), enc_(e), d_(d) {}
    double read(T t) {
        if (enc_ == Enc::Ascii) {
            c_.skip_ws_and_newlines();
            while (text::iequals_prefix(c_.token_peek(), "comment")) {
                c_.next_line();
                c_.skip_ws_and_newlines();
            }
            return c_.number<double>("PLY value");
        }
        // one bounds check per value, then a plain load (byte-swapped for big-endian files)
        const std::size_t n = size_of(t);
        std::uint8_t b[8];
        std::memcpy(b, r_.bytes(n), n);
        if (enc_ == Enc::BE) std::reverse(b, b + n);  // little-endian hosts only (x86, wasm)
        switch (t) {
            case T::I8: return double(std::int8_t(b[0]));
            case T::U8: return double(b[0]);
            case T::I16: return double(load_le<std::int16_t>(b));
            case T::U16: return double(load_le<std::uint16_t>(b));
            case T::I32: return double(load_le<std::int32_t>(b));
            case T::U32: return double(load_le<std::uint32_t>(b));
            case T::F32: return double(load_le<float>(b));
            case T::F64: return double(load_le<double>(b));
        }
        return 0;
    }
    void skip(T t, std::uint64_t n) {
        if (enc_ == Enc::Ascii) {
            for (std::uint64_t i = 0; i < n; ++i) read(t);
        } else {
            r_.skip(std::size_t(size_of(t) * n));
        }
    }
    void end_of_record() {
        if (enc_ == Enc::Ascii) c_.next_line();
    }
    std::size_t offset() const { return enc_ == Enc::Ascii ? c_.offset() : r_.pos(); }
    // Moves to byte `at` of the data (after a fast parse of the records before it).
    void seek(std::size_t at) {
        if (enc_ == Enc::Ascii) c_.set_position(at - (c_.offset() - c_.position()));
        else r_.seek(at);
    }
    ByteView data() const { return d_; }
    Enc encoding() const { return enc_; }

private:
    Reader r_;
    text::Cursor c_;
    Enc enc_;
    ByteView d_;
};

std::uint8_t to_u8(double v, T t) {
    if (t == T::F32 || t == T::F64) return std::uint8_t(v <= 0 ? 0 : v >= 1 ? 255 : v * 255 + 0.5);
    return std::uint8_t(v < 0 ? 0 : v > 255 ? 255 : v);
}

struct Layout {
    bool is_vertex = false, is_face = false, is_edge = false, vcolor = false, fcolor = false, ecolor = false, vnormal = false;
    int ix = -1, iy = -1, iz = -1, inx = -1, iny = -1, inz = -1, ir = -1, ig = -1, ib = -1, ia = -1, iidx = -1, ie1 = -1, ie2 = -1;
};

Layout layout(const Element& e) {
    Layout L;
    L.is_vertex = e.name == "vertex";
    L.is_face = e.name == "face";
    L.is_edge = e.name == "edge";
    for (int k = 0; k < int(e.props.size()); ++k) {
        const auto& n = e.props[std::size_t(k)].name;
        if (n == "x") L.ix = k; else if (n == "y") L.iy = k; else if (n == "z") L.iz = k;
        else if (n == "nx") L.inx = k; else if (n == "ny") L.iny = k; else if (n == "nz") L.inz = k;
        else if (n == "red" || n == "r" || n == "diffuse_red") L.ir = k;
        else if (n == "green" || n == "g" || n == "diffuse_green") L.ig = k;
        else if (n == "blue" || n == "b" || n == "diffuse_blue") L.ib = k;
        else if (n == "alpha") L.ia = k;
        else if (n == "vertex_indices" || n == "vertex_index") L.iidx = k;
        else if (n == "vertex1") L.ie1 = k; else if (n == "vertex2") L.ie2 = k;
    }
    if (L.is_vertex && (L.ix < 0 || L.iy < 0 || L.iz < 0)) fail(ErrorCode::Malformed, "vertex element without x/y/z");
    L.vcolor = L.is_vertex && L.ir >= 0 && L.ig >= 0 && L.ib >= 0;
    L.fcolor = L.is_face && L.ir >= 0 && L.ig >= 0 && L.ib >= 0;
    L.ecolor = L.is_edge && L.ir >= 0 && L.ig >= 0 && L.ib >= 0;
    L.vnormal = L.is_vertex && L.inx >= 0 && L.iny >= 0 && L.inz >= 0;
    return L;
}

struct FaceRun { std::uint32_t triangles; Color color; };

// What a range of records contributes, in record order.
struct Out {
    // In place: when set, positions / colours / indices go straight into the mesh arrays here.
    float* pos_at = nullptr;
    float* nrm_at = nullptr;
    std::uint8_t* col_at = nullptr;
    std::uint32_t* idx_at = nullptr;
    std::vector<float> pos;
    std::vector<float> nrm;
    std::vector<std::uint8_t> col;
    std::vector<std::uint32_t> idx;
    std::vector<FaceRun> faces;  // runs of faces of one colour, in order
    std::vector<std::uint32_t> edges;    // vertex index pairs (an index outside 32 bits is stored as 2^32 - 1: out of range)
    std::vector<std::uint8_t> edge_col;  // rgba per edge, when the edge element has colours
    // Binary parts placed by a guessed layout: the length every list property must have (unused for others);
    // a record with another length makes the fast parse refuse
    const std::vector<std::uint64_t>* expect = nullptr;

    // A face of `triangles` triangles and colour c: joins the run before it when that has its colour (the face
    // groups made from the runs are the same).
    void face(std::uint32_t triangles, Color c) {
        if (!faces.empty() && faces.back().color == c) faces.back().triangles += triangles;
        else faces.push_back({triangles, c});
    }
};

// --- fast record parse ------------------------------------------------------------------------------
//
// The fast parses read records exactly as parse_records does (every value as a double, the same checks), without
// per-value bounds checks through Reader or Cursor. They refuse (false) whatever the generic reader would treat in
// another way or report as an error: truncation, a comment line or a malformed number in an ASCII body, an
// implausible list length, a negative index. The generic reader then parses the records again and decides.

// What one record contributes to Out (shared by the fast parses; the generic parse_records writes the same).
struct RecordSink {
    const Element& e;
    const Layout& L;
    Out& o;
    std::size_t tris = 0;  // triangles written in place
    std::size_t before = 0;

    std::size_t triangles_so_far() const { return o.idx_at ? tris * 3 : o.idx.size(); }
    void start() { before = triangles_so_far(); }
    void fan(const std::uint32_t* c, std::uint64_t n) {
        if (o.idx_at) {
            for (std::uint64_t j = 1; j + 1 < n; ++j) {
                std::uint32_t* t = o.idx_at + 3 * tris++;
                t[0] = c[0]; t[1] = c[j]; t[2] = c[j + 1];
            }
        } else {
            for (std::uint64_t j = 1; j + 1 < n; ++j) o.idx.insert(o.idx.end(), {c[0], c[j], c[j + 1]});
        }
    }
    void rgba(const double* vals, std::uint8_t out[4]) const {
        out[0] = to_u8(vals[L.ir], e.props[std::size_t(L.ir)].type);
        out[1] = to_u8(vals[L.ig], e.props[std::size_t(L.ig)].type);
        out[2] = to_u8(vals[L.ib], e.props[std::size_t(L.ib)].type);
        out[3] = L.ia >= 0 ? to_u8(vals[L.ia], e.props[std::size_t(L.ia)].type) : std::uint8_t(255);
    }
    // Record i (of this part) with its scalar values `vals`.
    void finish(std::uint64_t i, const double* vals) {
        if (L.is_vertex) {
            const float xyz[3] = {float(vals[L.ix]), float(vals[L.iy]), float(vals[L.iz])};
            if (o.pos_at) std::memcpy(o.pos_at + 3 * i, xyz, 12);
            else o.pos.insert(o.pos.end(), xyz, xyz + 3);
            if (L.vnormal) {
                const float nxyz[3] = {float(vals[L.inx]), float(vals[L.iny]), float(vals[L.inz])};
                if (o.nrm_at) std::memcpy(o.nrm_at + 3 * i, nxyz, 12);
                else o.nrm.insert(o.nrm.end(), nxyz, nxyz + 3);
            }
            if (L.vcolor) {
                std::uint8_t c[4];
                rgba(vals, c);
                if (o.col_at) std::memcpy(o.col_at + 4 * i, c, 4);
                else o.col.insert(o.col.end(), c, c + 4);
            }
        } else if (L.fcolor) {
            std::uint8_t c[4];
            rgba(vals, c);
            o.face(std::uint32_t((triangles_so_far() - before) / 3), Color{c[0], c[1], c[2], c[3]});
        } else if (L.is_edge && L.ie1 >= 0 && L.ie2 >= 0) {
            auto index = [](double v) { return v >= 0 && v < 4294967295.0 ? std::uint32_t(v) : 0xFFFFFFFFu; };
            o.edges.insert(o.edges.end(), {index(vals[L.ie1]), index(vals[L.ie2])});
            if (L.ecolor) {
                std::uint8_t c[4];
                rgba(vals, c);
                o.edge_col.insert(o.edge_col.end(), c, c + 4);
            }
        }
    }
};

// Calls f(U()) with the C++ type U of PLY type t.
template <class F> decltype(auto) with_type(T t, F&& f) {
    switch (t) {
        case T::I8: return f(std::int8_t());
        case T::U8: return f(std::uint8_t());
        case T::I16: return f(std::int16_t());
        case T::U16: return f(std::uint16_t());
        case T::I32: return f(std::int32_t());
        case T::U32: return f(std::uint32_t());
        case T::F32: return f(float());
        case T::F64: break;
    }
    return f(double());
}

template <bool BigEndian, class U> U load_as(const std::uint8_t* q) {
    U v;
    std::memcpy(&v, q, sizeof(U));
    if constexpr (BigEndian && sizeof(U) == 2) v = U(__builtin_bswap16(std::uint16_t(v)));
    if constexpr (BigEndian && sizeof(U) == 4) v = std::bit_cast<U>(__builtin_bswap32(std::bit_cast<std::uint32_t>(v)));
    if constexpr (BigEndian && sizeof(U) == 8) v = std::bit_cast<U>(__builtin_bswap64(std::bit_cast<std::uint64_t>(v)));
    return v;
}

// Value of type t at q as a double (as ValueReader::read gives it).
template <bool BigEndian> double load_value(const std::uint8_t* q, T t) {
    return with_type(t, [q](auto u) { return double(load_as<BigEndian, decltype(u)>(q)); });
}

template <bool BigEndian> struct BinarySource {
    const std::uint8_t* p;
    const std::uint8_t* e;
    bool next(T t, double& v) {
        const std::size_t n = size_of(t);
        if (std::size_t(e - p) < n) return false;
        v = load_value<BigEndian>(p, t);
        p += n;
        return true;
    }
    bool skip(T t, std::uint64_t n) {
        if (n > std::size_t(e - p) / size_of(t)) return false;
        p += std::size_t(n) * size_of(t);
        return true;
    }
    void end_record() {}
};

struct AsciiSource {
    const char* p;
    const char* e;
    bool next(T, double& v) {
        while (p < e && (text::is_space(*p) || *p == '\n')) ++p;
        if (p < e && (*p | 0x20) == 'c') return false;  // maybe a comment line: the generic reader's
        const char* b = p + (p < e && *p == '+');
        const char* q = text::parse_real(b, e, v);
        if (!q) return false;
        p = q;
        return true;
    }
    bool skip(T t, std::uint64_t n) {
        double v;
        for (std::uint64_t i = 0; i < n; ++i)
            if (!next(t, v)) return false;
        return true;
    }
    void end_record() {
        const void* nl = p < e ? std::memchr(p, '\n', std::size_t(e - p)) : nullptr;
        p = nl ? static_cast<const char*>(nl) + 1 : e;
    }
};

// Records of any layout, value by value.
template <class Source> bool parse_fast(const Element& e, const Layout& L, Source& s, std::uint64_t count, Out& o) {
    const int np = int(e.props.size());
    if (np > 16) return false;
    std::vector<std::uint32_t> poly;
    RecordSink sink{e, L, o};
    if (L.is_vertex && !o.pos_at) o.pos.reserve(o.pos.size() + std::size_t(count) * 3);
    if (L.is_face && !o.idx_at) o.idx.reserve(o.idx.size() + std::size_t(count) * 3);
    for (std::uint64_t i = 0; i < count; ++i) {
        double vals[16] = {};
        sink.start();
        for (int k = 0; k < np; ++k) {
            const Property& p = e.props[std::size_t(k)];
            if (!p.list) {
                if (!s.next(p.type, vals[k])) return false;
                continue;
            }
            double nd = 0;
            if (!s.next(p.count_type, nd) || nd < 0 || nd > 1e7) return false;
            const auto n = std::uint64_t(nd);
            if (!(L.is_face && k == L.iidx)) {
                if (!s.skip(p.type, n)) return false;
                continue;
            }
            poly.resize(std::size_t(n));
            for (std::uint64_t j = 0; j < n; ++j) {
                double v = 0;
                if (!s.next(p.type, v) || v < 0) return false;
                poly[j] = std::uint32_t(v);
            }
            sink.fan(poly.data(), n);
        }
        s.end_record();
        sink.finish(i, vals);
    }
    return true;
}

// The layout of a binary element whose lists all have known lengths: every value at a fixed offset of a record.
struct FixedLayout {
    struct Field { std::uint32_t at; T type; std::uint8_t slot; };
    Field scalars[16];   // the values a record contributes (RecordSink::finish), but x, y, z when `xyz`
    Field lists[16];     // every list: the offset of its count; slot = the property
    std::uint64_t list_n[16];
    std::size_t ns = 0, nl = 0, rec = 0;
    bool xyz = false;              // vertex x, y, z of one type, at xyz_at
    std::uint32_t xyz_at[3] = {};
    T xyz_type = T::F32;
    bool index = false;            // a face index list: index_n values from index_at
    std::size_t index_list = 0;    // its entry in `lists`
    std::uint32_t index_at = 0;
    std::uint64_t index_n = 0;
    T index_type = T::U8;
};

// Records [0, count) at p with layout F; PosU / CountU / IndexU: the types of x, y, z and of the index list's count
// and values (std::nullptr_t: read through the generic fields).
template <bool BigEndian, class PosU, class CountU, class IndexU>
bool fixed_records(const FixedLayout& F, RecordSink& sink, const std::uint8_t* p, std::uint64_t count) {
    double vals[16] = {};
    std::uint32_t poly[64];
    for (std::uint64_t i = 0; i < count; ++i, p += F.rec) {
        sink.start();
        for (std::size_t k = 0; k < F.nl; ++k) {
            if constexpr (!std::is_same_v<CountU, std::nullptr_t>)
                if (k == F.index_list) {
                    if (double(load_as<BigEndian, CountU>(p + F.lists[k].at)) != double(F.list_n[k])) return false;
                    continue;
                }
            if (load_value<BigEndian>(p + F.lists[k].at, F.lists[k].type) != double(F.list_n[k])) return false;
        }
        if constexpr (!std::is_same_v<PosU, std::nullptr_t>)
        {
            vals[sink.L.ix] = double(load_as<BigEndian, PosU>(p + F.xyz_at[0]));
            vals[sink.L.iy] = double(load_as<BigEndian, PosU>(p + F.xyz_at[1]));
            vals[sink.L.iz] = double(load_as<BigEndian, PosU>(p + F.xyz_at[2]));
        }
        for (std::size_t k = 0; k < F.ns; ++k) vals[F.scalars[k].slot] = load_value<BigEndian>(p + F.scalars[k].at, F.scalars[k].type);
        if (F.index) {
            for (std::uint64_t j = 0; j < F.index_n; ++j) {
                double v;
                if constexpr (std::is_same_v<IndexU, std::nullptr_t>) v = load_value<BigEndian>(p + F.index_at + j * size_of(F.index_type), F.index_type);
                else v = double(load_as<BigEndian, IndexU>(p + F.index_at + j * sizeof(IndexU)));
                if (v < 0) return false;
                poly[j] = std::uint32_t(v);
            }
            sink.fan(poly, F.index_n);
        }
        sink.finish(i, vals);
    }
    return true;
}

// fixed_records for vertex records written in place (Out::pos_at, and nrm_at / col_at when used), x y z of type PosU.
template <bool BigEndian, class PosU> void fixed_vertices(const FixedLayout& F, RecordSink& sink, const std::uint8_t* p, std::uint64_t count) {
    const Layout& L = sink.L;
    float* pos = sink.o.pos_at;
    if (F.ns == 0) {  // x y z only
        for (std::uint64_t i = 0; i < count; ++i, p += F.rec)
            for (int c = 0; c < 3; ++c) pos[3 * i + std::size_t(c)] = float(double(load_as<BigEndian, PosU>(p + F.xyz_at[c])));
        return;
    }
    double vals[16] = {};
    for (std::uint64_t i = 0; i < count; ++i, p += F.rec) {
        for (int c = 0; c < 3; ++c) pos[3 * i + std::size_t(c)] = float(double(load_as<BigEndian, PosU>(p + F.xyz_at[c])));
        for (std::size_t k = 0; k < F.ns; ++k) vals[F.scalars[k].slot] = load_value<BigEndian>(p + F.scalars[k].at, F.scalars[k].type);
        if (L.vnormal) {
            float* n = sink.o.nrm_at + 3 * i;
            n[0] = float(vals[L.inx]), n[1] = float(vals[L.iny]), n[2] = float(vals[L.inz]);
        }
        if (L.vcolor) sink.rgba(vals, sink.o.col_at + 4 * i);
    }
}

// fixed_records for face records whose only list is the index list (count CountU, indices IndexU), triangles
// written in place (Out::idx_at). False at a record the generic reader would read in another way.
template <bool BigEndian, class CountU, class IndexU>
bool fixed_faces(const FixedLayout& F, RecordSink& sink, const std::uint8_t* p, std::uint64_t count) {
    const Layout& L = sink.L;
    const std::uint64_t n = F.index_n;
    const double nd = double(n);
    const std::uint32_t count_at = F.lists[0].at;
    const std::uint32_t tris = n >= 3 ? std::uint32_t(n - 2) : 0;
    std::uint32_t* out = sink.o.idx_at;
    double vals[16] = {};
    std::uint32_t poly[64];
    for (std::uint64_t i = 0; i < count; ++i, p += F.rec) {
        if (double(load_as<BigEndian, CountU>(p + count_at)) != nd) return false;
        const std::uint8_t* q = p + F.index_at;
        for (std::uint64_t j = 0; j < n; ++j) {
            const double v = double(load_as<BigEndian, IndexU>(q + j * sizeof(IndexU)));
            if (v < 0) return false;
            poly[j] = std::uint32_t(v);
        }
        for (std::uint64_t j = 1; j + 1 < n; ++j, out += 3) out[0] = poly[0], out[1] = poly[j], out[2] = poly[j + 1];
        if (L.fcolor) {
            for (std::size_t k = 0; k < F.ns; ++k) vals[F.scalars[k].slot] = load_value<BigEndian>(p + F.scalars[k].at, F.scalars[k].type);
            std::uint8_t c[4];
            sink.rgba(vals, c);
            sink.o.face(tris, Color{c[0], c[1], c[2], c[3]});
        }
    }
    sink.tris += std::size_t(count) * tris;
    return true;
}

// Binary records whose lists all have the lengths `expect` (per property; unused for scalars): every record has
// the same size and every value its offset. A record with another list length is refused.
template <bool BigEndian>
bool parse_fixed(const Element& e, const Layout& L, const std::uint8_t* p, const std::uint8_t* end, const std::vector<std::uint64_t>& expect,
                 std::uint64_t count, Out& o, const std::uint8_t*& stop) {
    const std::size_t np = e.props.size();
    if (np > 16) return false;
    FixedLayout F;
    const bool xyz = L.is_vertex && e.props[std::size_t(L.ix)].type == e.props[std::size_t(L.iy)].type &&
                     e.props[std::size_t(L.ix)].type == e.props[std::size_t(L.iz)].type;
    for (std::size_t k = 0; k < np; ++k) {
        const Property& q = e.props[k];
        const int ki = int(k);
        if (!q.list) {
            if (xyz && (ki == L.ix || ki == L.iy || ki == L.iz)) {
                F.xyz_at[ki == L.ix ? 0 : ki == L.iy ? 1 : 2] = std::uint32_t(F.rec);
            } else if (ki == L.ix || ki == L.iy || ki == L.iz || ki == L.inx || ki == L.iny || ki == L.inz || ki == L.ir || ki == L.ig ||
                       ki == L.ib || ki == L.ia || ki == L.ie1 || ki == L.ie2) {
                F.scalars[F.ns++] = {std::uint32_t(F.rec), q.type, std::uint8_t(k)};
            }
            F.rec += size_of(q.type);
            continue;
        }
        if (expect[k] > 64) return false;
        F.list_n[F.nl] = expect[k];
        F.lists[F.nl++] = {std::uint32_t(F.rec), q.count_type, std::uint8_t(k)};
        F.rec += size_of(q.count_type);
        if (L.is_face && ki == L.iidx) {
            F.index = true;
            F.index_list = F.nl - 1;
            F.index_at = std::uint32_t(F.rec);
            F.index_n = expect[k];
            F.index_type = q.type;
        }
        F.rec += std::size_t(expect[k]) * size_of(q.type);
    }
    F.xyz = xyz;
    if (xyz) F.xyz_type = e.props[std::size_t(L.ix)].type;
    if (F.rec == 0 || count > std::size_t(end - p) / F.rec) return false;
    RecordSink sink{e, L, o};
    bool ok;
    const Out& o_ = o;
    if (F.xyz && o_.pos_at && (!L.vnormal || o_.nrm_at) && (!L.vcolor || o_.col_at)) {
        with_type(F.xyz_type, [&](auto u) { fixed_vertices<BigEndian, decltype(u)>(F, sink, p, count); });
        ok = true;
    } else if (L.is_face && F.index && F.nl == 1 && o_.idx_at)
        ok = with_type(F.lists[0].type, [&](auto c) {
            return with_type(F.index_type, [&](auto u) { return fixed_faces<BigEndian, decltype(c), decltype(u)>(F, sink, p, count); });
        });
    else if (F.xyz)
        ok = with_type(F.xyz_type, [&](auto u) { return fixed_records<BigEndian, decltype(u), std::nullptr_t, std::nullptr_t>(F, sink, p, count); });
    else if (F.index)
        ok = with_type(F.lists[F.index_list].type, [&](auto c) {
            return with_type(F.index_type, [&](auto u) { return fixed_records<BigEndian, std::nullptr_t, decltype(c), decltype(u)>(F, sink, p, count); });
        });
    else
        ok = fixed_records<BigEndian, std::nullptr_t, std::nullptr_t, std::nullptr_t>(F, sink, p, count);
    if (ok) stop = p + F.rec * count;
    return ok;
}

// The list lengths of the record at p (false: not readable, or one the generic reader refuses).
template <bool BigEndian> bool first_layout(const Element& e, const std::uint8_t* p, const std::uint8_t* end, std::vector<std::uint64_t>& expect) {
    expect.assign(e.props.size(), 0);
    for (std::size_t k = 0; k < e.props.size(); ++k) {
        const Property& q = e.props[k];
        if (!q.list) {
            if (std::size_t(end - p) < size_of(q.type)) return false;
            p += size_of(q.type);
            continue;
        }
        if (std::size_t(end - p) < size_of(q.count_type)) return false;
        const double c = load_value<BigEndian>(p, q.count_type);
        if (!(c >= 0 && c <= 64)) return false;
        expect[k] = std::uint64_t(c);
        p += size_of(q.count_type);
        if (std::size_t(end - p) / size_of(q.type) < expect[k]) return false;
        p += std::size_t(expect[k]) * size_of(q.type);
    }
    return true;
}

// Rolls the vectors of an Out back to their sizes at construction.
struct OutMark {
    Out& o;
    std::size_t pos = o.pos.size(), nrm = o.nrm.size(), col = o.col.size(), idx = o.idx.size(), faces = o.faces.size(), edges = o.edges.size(),
                edge_col = o.edge_col.size();
    void rollback() const {
        o.pos.resize(pos), o.nrm.resize(nrm), o.col.resize(col), o.idx.resize(idx), o.faces.resize(faces), o.edges.resize(edges),
            o.edge_col.resize(edge_col);
    }
};

template <bool BigEndian> bool fast_binary(const Element& e, const Layout& L, const std::uint8_t* p, const std::uint8_t* end, std::uint64_t count, Out& o,
                                           const std::uint8_t*& stop) {
    const OutMark mark{o};
    std::vector<std::uint64_t> guess;
    const std::vector<std::uint64_t>* expect = o.expect;
    if (!expect && count > 0 && first_layout<BigEndian>(e, p, end, guess)) expect = &guess;
    if (expect && parse_fixed<BigEndian>(e, L, p, end, *expect, count, o, stop)) return true;
    if (o.expect) return false;
    mark.rollback();
    BinarySource<BigEndian> s{p, end};
    if (!parse_fast(e, L, s, count, o)) return false;
    stop = s.p;
    return true;
}

// The fast parse of `count` records at the reader's position; on success the reader is moved past them.
bool try_fast(const Element& e, const Layout& L, ValueReader& vr, std::uint64_t count, Out& o) {
    const ByteView d = vr.data();
    const std::size_t at = vr.offset();
    std::size_t end;
    if (vr.encoding() == Enc::Ascii) {
        AsciiSource s{d.text().data() + at, d.text().data() + d.size};
        if (!parse_fast(e, L, s, count, o)) return false;
        end = std::size_t(s.p - d.text().data());
    } else {
        const std::uint8_t* stop = nullptr;
        const bool ok = vr.encoding() == Enc::LE ? fast_binary<false>(e, L, d.data + at, d.data + d.size, count, o, stop)
                                                 : fast_binary<true>(e, L, d.data + at, d.data + d.size, count, o, stop);
        if (!ok) return false;
        end = std::size_t(stop - d.data);
    }
    vr.seek(end);
    return true;
}

void parse_records(const Element& e, const Layout& L, ValueReader& vr, std::uint64_t count, Out& o) {
    {
        const OutMark mark{o};
        if (try_fast(e, L, vr, count, o)) return;
        mark.rollback();
    }
    // the generic reader: Reader / Cursor checks on every value, errors where they occur
    std::vector<std::uint32_t> poly;
    std::vector<double> vals(std::max<std::size_t>(16, e.props.size()));
    RecordSink sink{e, L, o};
    if (L.is_vertex && !o.pos_at) o.pos.reserve(std::size_t(count) * 3);
    if (L.is_face && !o.idx_at) o.idx.reserve(std::size_t(count) * 3);
    for (std::uint64_t i = 0; i < count; ++i) {
        std::fill(vals.begin(), vals.end(), 0.0);
        sink.start();
        for (int k = 0; k < int(e.props.size()); ++k) {
            const Property& p = e.props[std::size_t(k)];
            if (!p.list) {
                vals[std::size_t(k)] = vr.read(p.type);
                continue;
            }
            const double nd = vr.read(p.count_type);
            if (nd < 0 || nd > 1e7) fail(ErrorCode::Malformed, "implausible list length", vr.offset());
            const auto n = std::uint64_t(nd);
            if (!(L.is_face && k == L.iidx)) {
                vr.skip(p.type, n);
                continue;
            }
            poly.resize(n);
            for (std::uint64_t j = 0; j < n; ++j) {
                const double v = vr.read(p.type);
                if (v < 0) fail(ErrorCode::Malformed, "negative face index", vr.offset());
                poly[j] = std::uint32_t(v);
            }
            sink.fan(poly.data(), n);
        }
        vr.end_of_record();
        sink.finish(i, vals.data());
    }
}


Scene decode(ByteView d, const DecodeOptions& options) {
    const std::size_t hdr_end_kw = d.find("end_header", 0, std::min<std::size_t>(d.size, 1 << 20));
    if (!d.starts_with("ply") || hdr_end_kw == ByteView::npos) fail(ErrorCode::Malformed, "missing PLY header");
    // The header ends with the line "end_header": its terminator is LF, CR LF or (files of old Mac software) a lone CR.
    std::size_t body = hdr_end_kw + 10;
    while (body < d.size && (d[body] == ' ' || d[body] == '\t')) ++body;
    if (body >= d.size || (d[body] != '\n' && d[body] != '\r')) fail(ErrorCode::Truncated, "header without body");
    body += d[body] == '\r' && body + 1 < d.size && d[body + 1] == '\n' ? 2 : 1;

    Enc enc = Enc::Ascii;
    std::vector<Element> elements;
    std::string header(d.text().substr(0, hdr_end_kw));
    for (std::size_t i = 0; i < header.size(); ++i)
        if (header[i] == '\r' && (i + 1 == header.size() || header[i + 1] != '\n')) header[i] = '\n';  // a lone CR ends a line too
    text::Cursor h(header);
    h.next_line();
    while (!h.eof()) {
        std::string_view kw = h.token();
        if (kw == "format") {
            std::string_view f = h.token();
            enc = f == "ascii" ? Enc::Ascii : f == "binary_little_endian" ? Enc::LE : f == "binary_big_endian" ? Enc::BE
                                                                                         : (fail(ErrorCode::Unsupported, "PLY format " + std::string(f)), Enc::Ascii);
        } else if (kw == "element") {
            Element e;
            e.name = std::string(h.token());
            e.count = std::uint64_t(h.integer("element count"));
            elements.push_back(std::move(e));
        } else if (kw == "property") {
            if (elements.empty()) fail(ErrorCode::Malformed, "property before element", h.offset());
            Property p;
            std::string_view t = h.token();
            if (t == "list") {
                p.list = true;
                if (!type_of(h.token(), p.count_type)) fail(ErrorCode::Malformed, "bad list count type", h.offset());
                t = h.token();
            }
            if (!type_of(t, p.type)) fail(ErrorCode::Malformed, "bad property type '" + std::string(t) + "'", h.offset());
            p.name = std::string(h.token());
            elements.back().props.push_back(std::move(p));
        }
        h.next_line();
    }

    Scene scene;
    scene.format = enc == Enc::Ascii ? "ply-ascii" : enc == Enc::LE ? "ply-binary-le" : "ply-binary-be";
    Mesh mesh;
    std::vector<std::uint32_t> all_pos;  // edge vertex index pairs
    std::vector<FaceRun> faces;
    std::vector<std::uint8_t> edge_colors;
    const unsigned threads = options.threads;
    std::size_t pos = body;          // start of the current element's records
    text::LineIndex lines;           // ASCII: the body lines (built on first use)
    for (const Element& e : elements) {
        const Layout L = layout(e);
        if (L.is_vertex) {
            if (e.count > d.size) fail(ErrorCode::Malformed, "vertex count exceeds file size");
            mesh.positions.reserve(std::size_t(e.count) * 3);
        }
        const std::uint64_t n = e.count;
        const std::size_t parts = n < 8192 ? 1 : thread_count(threads);
        std::vector<std::size_t> cut;   // record index at each part boundary
        std::vector<std::size_t> at;    // byte offset of each boundary
        std::vector<std::size_t> tri_at; // binary faces: triangles before each boundary
        for (std::size_t k = 0; k <= parts; ++k) cut.push_back(std::size_t(n * k / parts));
        std::vector<Slot<Out>> out(parts);
        std::size_t end = 0;
        bool done = false;
        if (enc != Enc::Ascii) {
            // record offsets at the boundaries: fixed size, guessed from the first record, or a pass over the list counts
            bool fixed = true;
            std::size_t rec = 0;
            for (const auto& p : e.props) { fixed &= !p.list; rec += size_of(p.type); }
            // Lists of one length in every record (triangle meshes): the layout of the first record repeats, which
            // every part checks for its records (Out::expect); a record that differs makes the skim pass place them all
            std::vector<std::uint64_t> expect(e.props.size(), 0);
            bool guessed = false;
            if (fixed) {
                if (std::uint64_t(rec) * n > d.size - pos && parts > 1) fail(ErrorCode::Truncated, "unexpected end of data", d.size);
                for (auto c : cut) at.push_back(pos + c * rec);
            } else {
                std::size_t o = pos, t = 0;
                bool ok = true;
                for (std::size_t q = 0; q < e.props.size() && ok; ++q) {
                    const auto& p = e.props[q];
                    if (!p.list) { o += size_of(p.type); continue; }
                    double c = -1;
                    if (o + size_of(p.count_type) <= d.size) c = ValueReader(d, o, enc).read(p.count_type);
                    ok = c >= 0 && c <= 64;  // parse_fixed: lists of at most 64 values
                    if (!ok) break;
                    expect[q] = std::uint64_t(c);
                    if (L.is_face && int(q) == L.iidx && expect[q] >= 3) t = std::size_t(expect[q]) - 2;
                    o += size_of(p.count_type) + std::size_t(expect[q]) * size_of(p.type);
                }
                rec = o - pos;
                if (ok && rec > 0 && o <= d.size && std::uint64_t(rec) * n <= d.size - pos) {
                    guessed = true;
                    for (auto c : cut) at.push_back(pos + c * rec), tri_at.push_back(c * t);
                }
            }
            // record r: the fixed-size properties plus, per list, its count and count * item size
            auto skim = [&] {
                at.clear();
                tri_at.clear();
                const bool le = enc == Enc::LE;
                auto count_at = [&](std::size_t o, T t) -> std::uint64_t {
                    const std::size_t sz = size_of(t);
                    if (o + sz > d.size) fail(ErrorCode::Truncated, "unexpected end of data", o);
                    std::uint64_t v = 0;
                    for (std::size_t i = 0; i < sz; ++i) v |= std::uint64_t(d[o + (le ? i : sz - 1 - i)]) << (8 * i);
                    double x;  // as ValueReader reads it: signed and float counts included
                    switch (t) {
                        case T::I8: x = double(std::int8_t(v)); break;
                        case T::I16: x = double(std::int16_t(v)); break;
                        case T::I32: x = double(std::int32_t(v)); break;
                        case T::F32: { std::uint32_t u = std::uint32_t(v); float f; std::memcpy(&f, &u, 4); x = f; break; }
                        case T::F64: std::memcpy(&x, &v, 8); break;
                        default: x = double(v); break;
                    }
                    if (!(x >= 0 && x <= 1e7)) fail(ErrorCode::Malformed, "implausible list length", o + sz);
                    return std::uint64_t(x);
                };
                std::size_t o = pos, r = 0, t = 0;
                for (std::size_t k = 0; k <= parts; ++k) {
                    const std::size_t stop = k < parts ? cut[k] : std::size_t(n);
                    for (; r < stop; ++r)
                        for (std::size_t q = 0; q < e.props.size(); ++q) {
                            const auto& p = e.props[q];
                            if (!p.list) { o += size_of(p.type); continue; }
                            const std::uint64_t c = count_at(o, p.count_type);
                            if (L.is_face && int(q) == L.iidx && c >= 3) t += std::size_t(c) - 2;
                            o += size_of(p.count_type) + std::size_t(c) * size_of(p.type);
                        }
                    tri_at.push_back(t);
                    if (o > d.size) fail(ErrorCode::Truncated, "unexpected end of data", d.size);
                    at.push_back(o);
                }
            };
            // One part: in place only where the layout is known without a skim (the sequential parse reports errors)
            const bool in_place = parts > 1 || (fixed ? std::uint64_t(rec) * n <= d.size - pos : guessed);
            if (in_place) {
                if (!fixed && !guessed) skim();
                // write in place: vertex records are one position (and colour) each; face triangles start
                // where the layout counted them
                const std::size_t pos0 = mesh.positions.size(), col0 = mesh.colors.size(), idx0 = mesh.indices.size(), nrm0 = mesh.normals.size();
                if (L.is_vertex) {
                    mesh.positions.resize(pos0 + std::size_t(n) * 3);
                    if (L.vnormal) mesh.normals.resize(nrm0 + std::size_t(n) * 3);
                    if (L.vcolor) mesh.colors.resize(col0 + std::size_t(n) * 4);
                }
                std::vector<Slot<char>> refused(parts);
                auto place_and_parse = [&] {
                    if (L.is_face && !tri_at.empty()) mesh.indices.resize(idx0 + tri_at.back() * 3);
                    std::vector<std::function<void()>> tasks;
                    for (std::size_t k = 0; k < parts; ++k)
                        tasks.push_back([&, k] {
                            Out& o = out[k].value;
                            o = {};
                            if (guessed) o.expect = &expect;
                            if (L.is_vertex) {
                                o.pos_at = mesh.positions.data() + pos0 + cut[k] * 3;
                                if (L.vnormal) o.nrm_at = mesh.normals.data() + nrm0 + cut[k] * 3;
                                if (L.vcolor) o.col_at = mesh.colors.data() + col0 + cut[k] * 4;
                            }
                            if (L.is_face && !tri_at.empty()) o.idx_at = mesh.indices.data() + idx0 + tri_at[k] * 3;
                            ValueReader vr(d, at[k], enc);
                            refused[k].value = 0;
                            if (!guessed) return parse_records(e, L, vr, cut[k + 1] - cut[k], o);
                            refused[k].value = !try_fast(e, L, vr, cut[k + 1] - cut[k], o);
                        });
                    run_all(tasks, threads);
                };
                place_and_parse();
                done = true;
                if (guessed && std::any_of(refused.begin(), refused.end(), [](const Slot<char>& r) { return r.value != 0; })) {
                    guessed = false;
                    if (parts > 1) {
                        skim();
                        place_and_parse();
                    } else {  // sequentially, below
                        mesh.positions.resize(pos0), mesh.normals.resize(nrm0), mesh.colors.resize(col0), mesh.indices.resize(idx0);
                        done = false;
                    }
                }
                end = at.back();
            }
        } else if (parts > 1) {
            // ASCII: one record per line (as the format specifies) lets every part start at its line;
            // each part must end exactly at the next part's line, else (records across lines,
            // comments or blank lines in the body) the element is parsed sequentially
            if (lines.empty()) lines = text::LineIndex(d.text(), body, threads);
            std::size_t used = 0;
            end = text::parallel_line_records(lines, pos, std::size_t(n), threads, used, [&](std::size_t k, std::size_t line, std::size_t, std::size_t count) {
                ValueReader vr(d, line, enc);
                parse_records(e, L, vr, count, out[k].value);
                return vr.offset();
            });
            done = end != std::string_view::npos && used == parts;
        }
        if (!done) {  // sequential
            out.assign(1, {});
            ValueReader vr(d, pos, enc);
            parse_records(e, L, vr, n, out[0].value);
            end = vr.offset();
        }
        pos = end;
        const std::size_t np = out.size();
        append_all(mesh.positions, np, [&](std::size_t k) -> auto& { return out[k].value.pos; }, threads);
        append_all(mesh.colors, np, [&](std::size_t k) -> auto& { return out[k].value.col; }, threads);
        append_all(mesh.normals, np, [&](std::size_t k) -> auto& { return out[k].value.nrm; }, threads);
        append_all(edge_colors, np, [&](std::size_t k) -> auto& { return out[k].value.edge_col; }, threads);
        append_all(mesh.indices, np, [&](std::size_t k) -> auto& { return out[k].value.idx; }, threads);
        append_all(faces, np, [&](std::size_t k) -> auto& { return out[k].value.faces; }, threads);
        append_all(all_pos, np, [&](std::size_t k) -> auto& { return out[k].value.edges; }, threads);
    }
    // face colour runs, in face order (runs of the parts that meet with one colour join here)
    std::uint32_t tri = 0;
    for (const FaceRun& f : faces) {
        if (!mesh.groups.empty() && mesh.groups.back().color == f.color && mesh.groups.back().first + mesh.groups.back().count == tri)
            mesh.groups.back().count += f.triangles;
        else
            mesh.groups.push_back({tri, f.triangles, f.color});
        tri += f.triangles;
    }
    const std::size_t nv = mesh.vertex_count();
    for (auto i : mesh.indices)
        if (i >= nv) fail(ErrorCode::Malformed, "face index " + std::to_string(i) + " >= vertex count " + std::to_string(nv));
    for (std::size_t k = 0; k + 1 < all_pos.size(); k += 2) {
        auto a = std::size_t(all_pos[k]), b = std::size_t(all_pos[k + 1]);
        if (a >= nv || b >= nv) fail(ErrorCode::Malformed, "edge index out of range");
        Polyline pl;
        pl.points = {mesh.positions[a * 3], mesh.positions[a * 3 + 1], mesh.positions[a * 3 + 2],
                     mesh.positions[b * 3], mesh.positions[b * 3 + 1], mesh.positions[b * 3 + 2]};
        if (!edge_colors.empty() && k / 2 * 4 + 3 < edge_colors.size()) {
            const std::uint8_t* c = &edge_colors[k / 2 * 4];
            pl.color = Color{c[0], c[1], c[2], c[3]};
        }
        scene.polylines.push_back(std::move(pl));
    }
    if (mesh.groups.size() == 1) {
        mesh.color = mesh.groups[0].color;
        mesh.groups.clear();
    }
    // A vertex that only an edge ends belongs to its polyline, not to the mesh: it is dropped from the vertex list (the
    // faces' indices follow). Without faces, the remaining vertices are a point cloud.
    if (!all_pos.empty()) {
        std::vector<char> keep(nv, 0);
        for (std::uint32_t i : mesh.indices) keep[i] = 1;
        std::vector<char> on_edge(nv, 0);
        for (std::uint32_t e : all_pos)
            if (e < nv) on_edge[e] = 1;
        std::vector<std::uint32_t> remap(nv, 0);
        std::size_t kept = 0;
        for (std::size_t v = 0; v < nv; ++v) {
            if (on_edge[v] && !keep[v]) continue;
            remap[v] = std::uint32_t(kept);
            std::copy_n(&mesh.positions[v * 3], 3, &mesh.positions[kept * 3]);
            if (!mesh.normals.empty()) std::copy_n(&mesh.normals[v * 3], 3, &mesh.normals[kept * 3]);
            if (!mesh.colors.empty()) std::copy_n(&mesh.colors[v * 4], 4, &mesh.colors[kept * 4]);
            ++kept;
        }
        mesh.positions.resize(kept * 3);
        if (!mesh.normals.empty()) mesh.normals.resize(kept * 3);
        if (!mesh.colors.empty()) mesh.colors.resize(kept * 4);
        for (std::uint32_t& i : mesh.indices) i = remap[i];
    }
    if (mesh.indices.empty()) {
        if (mesh.positions.empty()) return scene;
        mesh.topology = Topology::Points;
    }
    scene.meshes.push_back(std::move(mesh));
    return scene;
}

}  // namespace

const Decoder& ply() {
    static const SimpleDecoder d({"ply", "Polygon File Format (Stanford)", {"ply"}}, sniff, decode);
    return d;
}

}  // namespace cadcore::formats
