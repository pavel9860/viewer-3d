// Wavefront OBJ (+ MTL colours).
//
// Supported statements: v (x y z [w] or x y z r g b), f (v, v/t, v//n, v/t/n,
// negative indices, polygons fan-triangulated), l (polylines), o / g (new mesh),
// usemtl (colour of the faces and polylines that follow), mtllib (Kd, d, Tr via the resource loader),
// backslash line continuation. vt / s and unknown statements are ignored.
// Each object becomes one Mesh whose vertices are the (position, normal) pairs it references,
// renumbered locally in order of first use. "vn" normals are kept per vertex (0 0 0 where a corner has none);
// the "v x y z r g b" colour extension colours the vertices of the meshes that reference such a v (white
// elsewhere in that mesh). A "p" statement adds a point-cloud mesh named after the current object.
#include <algorithm>
#include <cstring>
#include <exception>
#include <functional>
#include <optional>
#include <string>
#include <type_traits>
#include <unordered_map>

#include "core/parallel.hpp"
#include "core/text.hpp"
#include "formats/registry.hpp"

namespace cadcore::formats {
namespace {

int sniff(ByteView d, std::string_view ext) {
    if (ext == "obj") return 1;
    return 0;  // OBJ has no signature; extension only
}

struct Material {
    Color color{200, 200, 200, 255};
};

void parse_mtl(std::string_view src, std::unordered_map<std::string, Material>& out) {
    text::Cursor c(src);
    c.set_hash_comments(true);
    Material* cur = nullptr;
    while (!c.eof()) {
        std::string_view kw = c.token();
        auto clamp = [](float v) { return std::uint8_t(v <= 0 ? 0 : v >= 1 ? 255 : v * 255.0f + 0.5f); };
        if (kw == "newmtl") {
            cur = &out[std::string(c.rest_of_line())];
            continue;
        }
        if (cur && kw == "Kd") {
            float r, g, b;
            if (c.try_number(r) && c.try_number(g) && c.try_number(b)) {
                cur->color.r = clamp(r); cur->color.g = clamp(g); cur->color.b = clamp(b);
            }
        } else if (cur && (kw == "d" || kw == "Tr")) {
            float v;
            if (c.try_number(v)) cur->color.a = clamp(kw == "d" ? v : 1.0f - v);
        }
        c.next_line();
    }
}

// Appends x, y, z (three push_backs: cheaper than a range insert for three values).
inline void push3(std::vector<float>& v, const float* p) {
    v.push_back(p[0]);
    v.push_back(p[1]);
    v.push_back(p[2]);
}

// Map of non-zero 64-bit keys to slots (0 = none), open addressing with linear probing. Insertions allocate nothing
// once grown (a flat-shaded mesh uses most positions with several normals: a node-based map allocated per pair).
class PairSlots {
public:
    // The slot of `key`, inserted as 0 when absent; valid until the next call.
    std::uint32_t& operator[](std::uint64_t key) {
        if (2 * (used_.size() + 1) > keys_.size()) grow();
        std::size_t i = index(key);
        while (keys_[i] != 0 && keys_[i] != key) i = (i + 1) & (keys_.size() - 1);
        if (keys_[i] == 0) {
            keys_[i] = key;
            used_.push_back(i);
        }
        return slots_[i];
    }
    void clear() {
        for (std::size_t i : used_) keys_[i] = 0, slots_[i] = 0;
        used_.clear();
    }

private:
    std::size_t index(std::uint64_t key) const { return std::size_t((key * 0x9E3779B97F4A7C15ull) >> shift_); }
    void grow() {
        std::vector<std::uint64_t> keys = std::move(keys_);
        std::vector<std::uint32_t> slots = std::move(slots_);
        const std::size_t cap = std::max<std::size_t>(64, keys.size() * 2);
        keys_.assign(cap, 0);
        slots_.assign(cap, 0);
        shift_ = 64 - unsigned(__builtin_ctzll(cap));
        used_.clear();
        for (std::size_t i = 0; i < keys.size(); ++i)
            if (keys[i]) (*this)[keys[i]] = slots[i];
    }
    std::vector<std::uint64_t> keys_;
    std::vector<std::uint32_t> slots_;
    std::vector<std::size_t> used_;  // occupied positions, for clear()
    unsigned shift_ = 64;
};

struct Builder {
    Scene& scene;
    const std::vector<float>& pos;      // global positions
    const std::vector<std::uint8_t>& vcol;  // global vertex colours (may be empty)
    const std::vector<char>& vhas;      // global: the v statement carried a colour
    const std::vector<float>& nrm;      // global normals
    std::vector<std::uint32_t> remap;   // global index -> local index + 1 (0 = unmapped) for the current mesh, no normal (one per v)
    // The first normal a position is used with (one per position on a smooth mesh): its local index + 1; later normals of
    // the same position go through `with_normal` (global index, normal) -> local index + 1
    struct First { std::uint32_t normal = 0, slot = 0; };
    std::vector<First> first;
    PairSlots with_normal;
    std::vector<std::uint32_t> touched, touched_first;
    Mesh* mesh = nullptr;
    std::size_t cur = 0;                // index of `mesh` in scene.meshes (the vector may reallocate)
    Color group_color{200, 200, 200, 255};

    void begin(std::string name) {
        for (auto g : touched) remap[g] = 0;
        for (auto g : touched_first) first[g] = {};
        touched.clear();
        touched_first.clear();
        with_normal.clear();
        finish_mesh();
        scene.meshes.emplace_back();
        cur = scene.meshes.size() - 1;
        mesh = &scene.meshes.back();
        mesh->name = std::move(name);
        start_group();
    }
    void start_group() {
        if (!mesh->groups.empty() && mesh->groups.back().count == 0) {
            mesh->groups.back().color = group_color;
            return;
        }
        mesh->groups.push_back({std::uint32_t(mesh->triangle_count()), 0, group_color});
    }
    // Appends vertex g (with normal n, 1-based, 0 = none) to `m`: position, then colour and normal arrays kept parallel.
    void add_vertex(Mesh& m, std::uint32_t g, std::uint32_t n) const {
        push3(m.positions, &pos[g * 3]);
        const std::size_t nv = m.vertex_count();
        const bool colored = !vcol.empty() && vhas[g];
        if (colored || !m.colors.empty()) {
            m.colors.resize((nv - 1) * 4, 255);
            if (colored) m.colors.insert(m.colors.end(), &vcol[g * 4], &vcol[g * 4] + 4);
            else m.colors.insert(m.colors.end(), {255, 255, 255, 255});
        }
        if (n || !m.normals.empty()) {
            m.normals.resize((nv - 1) * 3, 0.0f);
            if (n) push3(m.normals, &nrm[(n - 1) * 3]);
            else m.normals.insert(m.normals.end(), {0.0f, 0.0f, 0.0f});
        }
    }
    // Pads the colour and normal arrays of the current mesh to its vertex count.
    void finish_mesh() const {
        if (!mesh) return;
        if (!mesh->colors.empty()) mesh->colors.resize(mesh->vertex_count() * 4, 255);
        if (!mesh->normals.empty()) mesh->normals.resize(mesh->vertex_count() * 3, 0.0f);
    }
    std::uint32_t local(std::uint32_t g, std::uint32_t n) {
        if (g >= remap.size()) remap.resize(pos.size() / 3, 0), first.resize(pos.size() / 3);
        if (!n) {
            std::uint32_t& slot = remap[g];
            if (slot == 0) {
                add_vertex(*mesh, g, 0);
                slot = std::uint32_t(mesh->vertex_count());
                touched.push_back(g);
            }
            return slot - 1;
        }
        First& f = first[g];
        const bool is_first = f.slot == 0;
        std::uint32_t& slot = is_first || f.normal == n ? f.slot : with_normal[std::uint64_t(g) << 32 | n];
        if (slot == 0) {
            add_vertex(*mesh, g, n);
            slot = std::uint32_t(mesh->vertex_count());
            if (is_first) { f.normal = n; touched_first.push_back(g); }
        }
        return slot - 1;
    }
};

// --- statements -----------------------------------------------------------------------------------
//
// A text of several megabytes is cut at line starts into pieces that are scanned in parallel (scan_piece); each piece
// keeps its own v / vn data and a list of its other statements, which are then applied in file order on one thread
// (the meshes, the vertex dedup and every message depend on what came before), so the scene does not depend on the
// number of pieces. One piece applies each statement as soon as it is read. Indices are resolved when applied: a
// negative index counts back from the vertices read so far, which a piece knows only relative to its own start.

// The cursor of a piece: the rules of text::Cursor with '#' comments, on raw pointers.
struct Scan {
    const char* p;
    const char* e;
    const char* base;  // start of the text, for offsets
    std::size_t offset() const { return std::size_t(p - base); }
    void spaces() { while (p < e && text::is_space(*p)) ++p; }
    bool eol() { spaces(); return p >= e || *p == '\n' || *p == '#'; }
    void next_line() {
        if (p < e && *p == '\n') {  // usually there already
            ++p;
            return;
        }
        const void* nl = std::memchr(p, '\n', std::size_t(e - p));
        p = nl ? static_cast<const char*>(nl) + 1 : e;
    }
    template <class T> bool number(T& out) {
        spaces();
        const char* b = p;
        if (b < e && *b == '+') ++b;
        const char* end;
        if constexpr (std::is_floating_point_v<T>) end = text::parse_real(b, e, out);
        else end = text::parse_integer(b, e, out);
        if (!end) return false;
        p = end;
        return true;
    }
    template <class T> T need(const char* what) {
        T v{};
        if (!number(v)) fail(ErrorCode::Malformed, std::string(std::is_floating_point_v<T> ? "expected number for " : "expected integer for ") + what, offset());
        return v;
    }
    std::string_view token() {
        spaces();
        const char* b = p;
        while (p < e && !text::is_space(*p) && *p != '\n' && *p != '#') ++p;
        return {b, std::size_t(p - b)};
    }
    // The rest of the line before a comment, trailing blanks trimmed; moves to the next line.
    std::string_view rest_of_line() {
        spaces();
        const char* b = p;
        while (p < e && *p != '\n' && *p != '#') ++p;
        const char* end = p;
        while (end > b && text::is_space(end[-1])) --end;
        next_line();
        return {b, std::size_t(end - b)};
    }
};

// A statement other than v and vn.
struct Statement {
    enum Kind : std::uint8_t { Face, Line, Points, Object, Material, Library } kind;
    bool normals = false;        // Face / Line: after the vertex indices, the normal part of each corner (0: none)
    bool cut = false;            // reading stopped with an error inside this statement: only its indices are checked
    std::uint32_t count = 0;     // Face / Line / Points: indices; else the length of the text
    std::uint32_t v = 0, vn = 0; // v and vn statements of the piece before this one
    std::size_t at = 0;          // offset of the line (Object / Material / Library: of the text)
    bool indexed() const { return kind < Object; }
};

struct Piece {
    std::vector<float> pos, nrm;
    std::vector<std::uint8_t> vcol;  // 4 per vertex once a vertex of the piece has a colour (255 before)
    std::vector<char> vhas;          // with vcol: the v statement carried a colour
    std::vector<long long> idx;      // the indices of the statements, in order
    std::vector<Statement> statements;
    std::exception_ptr error;        // the error that stopped the piece; the statements before it are complete
};

// Applies statements in file order: the meshes, polylines, materials and messages of the scene.
class Applier {
public:
    Applier(Scene& scene, const DecodeOptions& opt, std::string_view src, const std::vector<float>& pos, const std::vector<std::uint8_t>& vcol,
            const std::vector<char>& vhas, const std::vector<float>& nrm)
        : scene_(scene), opt_(opt), src_(src), pos_(pos), b_{scene, pos, vcol, vhas, nrm, {}, {}, {}, {}, {}} {}

    // st with its indices at idx (st.count, then as many normal parts when st.normals); voff / noff: the v and vn
    // statements before the piece of st.
    void apply(const Statement& st, const long long* idx, std::size_t voff, std::size_t noff) {
        const long long nverts = static_cast<long long>(voff + st.v), nnormals = static_cast<long long>(noff + st.vn);
        switch (st.kind) {
            case Statement::Face:
            case Statement::Line: {
                if (!have_mesh_) {
                    b_.begin(pending_name_);
                    have_mesh_ = true;
                }
                const long long* ni = st.normals ? idx + st.count : nullptr;
                // Corner k: its position (0-based) and normal (1-based, 0 = none), indices resolved and checked.
                const auto corner = [&](std::uint32_t k, std::uint32_t& g, std::uint32_t& n) {
                    long long i = idx[k];
                    if (i < 0) i += nverts + 1;
                    if (i < 1 || i > nverts) fail(ErrorCode::Malformed, "face index " + std::to_string(i) + " out of range", index_offset(st.at, k));
                    g = std::uint32_t(i - 1);
                    long long vn = ni ? ni[k] : 0;
                    if (vn < 0) vn += nnormals + 1;
                    n = vn >= 1 && vn <= nnormals ? std::uint32_t(vn) : 0;
                };
                std::uint32_t g, n;
                if (st.cut || (st.kind == Statement::Face && st.count < 3)) {
                    for (std::uint32_t k = 0; k < st.count; ++k) corner(k, g, n);
                    if (!st.cut) scene_.warnings.push_back("face with fewer than 3 vertices skipped");
                    return;
                }
                poly_.clear();
                if (st.kind == Statement::Face) {
                    // The local index of every corner, in corner order (the order of first use), then the fan.
                    for (std::uint32_t k = 0; k < st.count; ++k) {
                        corner(k, g, n);
                        poly_.push_back(b_.local(g, n));
                    }
                    Mesh& m = *b_.mesh;
                    for (std::size_t k = 1; k + 1 < poly_.size(); ++k) {
                        m.indices.push_back(poly_[0]);
                        m.indices.push_back(poly_[k]);
                        m.indices.push_back(poly_[k + 1]);
                    }
                    m.groups.back().count += std::uint32_t(poly_.size() - 2);
                    return;
                }
                for (std::uint32_t k = 0; k < st.count; ++k) {
                    corner(k, g, n);
                    poly_.push_back(g);
                }
                if (poly_.size() >= 2) {
                    Polyline pl;
                    pl.color = line_color_;
                    for (auto v : poly_) pl.points.insert(pl.points.end(), &pos_[v * 3], &pos_[v * 3] + 3);
                    scene_.polylines.push_back(std::move(pl));
                }
                return;
            }
            case Statement::Points:
                for (std::uint32_t k = 0; k < st.count; ++k) {
                    long long i = idx[k];
                    if (i < 0) i += nverts + 1;
                    if (i < 1 || i > nverts) fail(ErrorCode::Malformed, "point index out of range", index_offset(st.at, k));
                    if (st.cut) continue;
                    if (points_mesh_ < 0) {  // the first p of this object: a point cloud mesh of its own, in file order
                        scene_.meshes.emplace_back();
                        scene_.meshes.back().name = pending_name_;
                        scene_.meshes.back().topology = Topology::Points;
                        points_mesh_ = std::ptrdiff_t(scene_.meshes.size() - 1);
                        if (b_.mesh) b_.mesh = &scene_.meshes[b_.cur];  // emplace_back may have moved the meshes
                    }
                    b_.add_vertex(scene_.meshes[std::size_t(points_mesh_)], std::uint32_t(i - 1), 0);
                }
                return;
            case Statement::Object:
                pending_name_ = std::string(text(st));
                points_mesh_ = -1;
                if (have_mesh_ && b_.mesh->triangle_count() == 0) b_.mesh->name = pending_name_;
                else have_mesh_ = false;
                return;
            case Statement::Material: {
                auto it = materials_.find(std::string(text(st)));
                b_.group_color = line_color_ = it != materials_.end() ? it->second.color : Color{200, 200, 200, 255};
                if (have_mesh_) b_.start_group();
                return;
            }
            case Statement::Library: {
                const std::string_view file = text(st);
                if (!opt_.load_resource) {
                    scene_.warnings.push_back("material library '" + std::string(file) + "' not loaded (no resource loader)");
                } else if (auto bytes = opt_.load_resource(file)) {
                    parse_mtl({reinterpret_cast<const char*>(bytes->data()), bytes->size()}, materials_);
                } else if (auto dot = file.rfind('.'); dot != std::string_view::npos && file.substr(dot) != ".mtl" &&
                           (bytes = opt_.load_resource(std::string(file.substr(0, dot)) + ".mtl"))) {
                    // Exporters sometimes reference "x.mat" while writing "x.mtl"; assimp applies the same fallback.
                    scene_.notes.push_back("material library '" + std::string(file) + "' resolved as '" + std::string(file.substr(0, dot)) + ".mtl'");
                    parse_mtl({reinterpret_cast<const char*>(bytes->data()), bytes->size()}, materials_);
                } else {
                    scene_.warnings.push_back("material library '" + std::string(file) + "' not found");
                }
                return;
            }
        }
    }
    void finish() { b_.finish_mesh(); }

private:
    std::string_view text(const Statement& st) const { return src_.substr(st.at, st.count); }
    // Offset after the k-th vertex index of the index statement at `line` (where a sequential reader stops at a bad index).
    std::size_t index_offset(std::size_t line, std::size_t k) const {
        Scan s{src_.data() + line, src_.data() + src_.size(), src_.data()};
        s.token();
        for (std::size_t i = 0;; ++i) {
            long long v;
            s.number(v);
            if (i == k) return s.offset();
            for (int slash = 0; s.p < s.e && *s.p == '/'; ++slash) {
                ++s.p;
                s.number(v);
            }
        }
    }

    Scene& scene_;
    const DecodeOptions& opt_;
    std::string_view src_;
    const std::vector<float>& pos_;
    Builder b_;
    std::unordered_map<std::string, Material> materials_;
    std::vector<std::uint32_t> poly_;  // the statement's corners: local indices (f) or positions (l)
    std::ptrdiff_t points_mesh_ = -1;  // scene.meshes index of the point-cloud mesh of the current object
    std::string pending_name_ = "default";
    bool have_mesh_ = false;
    Color line_color_{0, 0, 0, 255};  // Polyline::color until a usemtl names a material
};

// Reads the statements of text[begin, end) (whole lines) into pc: v and vn data, and every other statement, which is
// handed to statement(st) once read (its indices are pc.idx[at..], at = pc.idx.size() before it). After an error,
// a statement cut by it is handed over too (st.cut) and the error is kept in pc.error.
template <class OnStatement> void scan_piece(std::string_view text, std::size_t begin, std::size_t end, Piece& pc, OnStatement&& statement) {
    Scan s{text.data() + begin, text.data() + end, text.data()};
    std::vector<long long> parts;  // normal parts of the statement being read
    Statement st{};
    bool open = false;  // st is being read
    try {
        while (s.p < s.e) {
            const std::size_t line = s.offset();
            const std::string_view kw = s.token();
            if (kw.empty()) {
                s.next_line();
                continue;
            }
            const char k0 = kw[0];
            if (kw.size() == 1 && k0 == 'v') {
                float xyz[3];
                for (float& v : xyz) v = s.need<float>("vertex");
                push3(pc.pos, xyz);
                float extra[4];
                int ne = 0;
                while (ne < 4 && s.number(extra[ne])) ++ne;
                if (ne >= 3) {  // x y z r g b extension
                    if (pc.vcol.empty()) {
                        pc.vcol.assign((pc.pos.size() / 3 - 1) * 4, 255);
                        pc.vhas.assign(pc.pos.size() / 3 - 1, 0);
                    }
                    for (int k = 0; k < 3; ++k) pc.vcol.push_back(std::uint8_t(extra[k] <= 0 ? 0 : extra[k] >= 1 ? 255 : extra[k] * 255 + 0.5f));
                    pc.vcol.push_back(255);
                    pc.vhas.push_back(1);
                } else if (!pc.vcol.empty()) {
                    pc.vcol.insert(pc.vcol.end(), {255, 255, 255, 255});
                    pc.vhas.push_back(0);
                }
            } else if (kw == "vn") {
                float n[3] = {0, 0, 0};
                for (float& v : n)
                    if (!s.number(v)) break;
                push3(pc.nrm, n);
            } else if (kw.size() == 1 && (k0 == 'f' || k0 == 'l' || k0 == 'p')) {
                // f and l: v, v/vt, v//vn or v/vt/vn per corner (the texture part is skipped); p: v only
                const bool slashes = k0 != 'p';
                st = {k0 == 'f' ? Statement::Face : k0 == 'l' ? Statement::Line : Statement::Points, false, false, 0,
                      std::uint32_t(pc.pos.size() / 3), std::uint32_t(pc.nrm.size() / 3), line};
                open = true;
                const std::size_t first = pc.idx.size();
                parts.clear();  // the normal parts once one is set (zeros for the corners before)
                bool any = false;
                while (!s.eol()) {
                    pc.idx.push_back(s.need<long long>(slashes ? "face index" : "point index"));
                    ++st.count;
                    if (!slashes || s.p >= s.e || *s.p != '/') {
                        if (any) parts.push_back(0);
                        continue;
                    }
                    long long vn = 0;
                    for (int slash = 0; s.p < s.e && *s.p == '/'; ++slash) {
                        ++s.p;
                        long long part;
                        if (s.number(part) && slash == 1) vn = part;
                    }
                    if (!any && vn != 0) {
                        any = true;
                        parts.assign(st.count - 1, 0);
                    }
                    if (any) parts.push_back(vn);
                }
                if (any) {
                    st.normals = true;
                    pc.idx.insert(pc.idx.end(), parts.begin(), parts.end());
                }
                open = false;
                statement(st, first);
            } else if (kw == "o" || kw == "g" || kw == "usemtl" || kw == "mtllib") {
                const std::string_view t = s.rest_of_line();
                st = {kw == "usemtl" ? Statement::Material : kw == "mtllib" ? Statement::Library : Statement::Object, false, false,
                      std::uint32_t(t.size()), std::uint32_t(pc.pos.size() / 3), std::uint32_t(pc.nrm.size() / 3), std::size_t(t.data() - text.data())};
                statement(st, pc.idx.size());
                continue;
            }
            s.next_line();
        }
    } catch (...) {
        pc.error = std::current_exception();
        if (open) {
            st.cut = true;
            statement(st, pc.idx.size() - st.count);
        }
    }
}

Scene decode(ByteView d, const DecodeOptions& opt) {
    Scene scene;
    scene.format = "obj";
    // Line continuations are rare; normalise them once instead of handling them in the tokenizer.
    std::string utf8, joined;
    std::string_view src = text::as_utf8(d.text(), utf8);
    if (src.find("\\\n") != std::string_view::npos || src.find("\\\r\n") != std::string_view::npos) {
        joined.reserve(src.size());
        for (std::size_t i = 0; i < src.size(); ++i) {
            if (src[i] == '\\' && i + 1 < src.size() && (src[i + 1] == '\n' || (src[i + 1] == '\r' && i + 2 < src.size() && src[i + 2] == '\n'))) {
                joined.push_back(' ');
                i += src[i + 1] == '\r' ? 2 : 1;
            } else {
                joined.push_back(src[i]);
            }
        }
        src = joined;
    }

    constexpr std::size_t kMinPiece = 1 << 20;
    const std::size_t parts = std::max<std::size_t>(1, std::min<std::size_t>(thread_count(opt.threads), src.size() / kMinPiece));
    std::vector<Slot<Piece>> pieces(parts);
    std::vector<float> pos, nrm;
    std::vector<std::uint8_t> vcol;
    std::vector<char> vhas;
    std::optional<Applier> apply;
    if (parts == 1) {
        // One piece: each statement is applied as soon as it is read (its indices are then dropped).
        Piece& pc = pieces[0].value;
        apply.emplace(scene, opt, src, pc.pos, pc.vcol, pc.vhas, pc.nrm);
        scan_piece(src, 0, src.size(), pc, [&](const Statement& st, std::size_t at) {
            apply->apply(st, pc.idx.data() + at, 0, 0);
            pc.idx.clear();
        });
        if (pc.error) std::rethrow_exception(pc.error);
    } else {
        std::vector<std::size_t> cut{0};
        for (std::size_t k = 1; k < parts; ++k) {
            const std::size_t nl = src.find('\n', std::max(cut.back(), src.size() * k / parts));
            cut.push_back(nl == std::string_view::npos ? src.size() : nl + 1);
        }
        cut.push_back(src.size());
        std::vector<std::function<void()>> tasks;
        for (std::size_t k = 0; k < parts; ++k)
            tasks.push_back([&, k] {
                Piece& pc = pieces[k].value;
                scan_piece(src, cut[k], cut[k + 1], pc, [&pc](const Statement& st, std::size_t) { pc.statements.push_back(st); });
            });
        run_all(tasks, opt.threads);
        // The v and vn data of all pieces, in order; then the statements.
        append_all(pos, parts, [&](std::size_t k) -> auto& { return pieces[k].value.pos; }, opt.threads);
        append_all(nrm, parts, [&](std::size_t k) -> auto& { return pieces[k].value.nrm; }, opt.threads);
        bool colored = false;
        for (const auto& slot : pieces) colored |= !slot.value.vcol.empty();
        if (colored)
            for (const auto& slot : pieces) {
                const Piece& pc = slot.value;
                if (pc.vcol.empty()) {
                    vcol.insert(vcol.end(), pc.pos.size() / 3 * 4, 255);
                    vhas.insert(vhas.end(), pc.pos.size() / 3, 0);
                } else {
                    vcol.insert(vcol.end(), pc.vcol.begin(), pc.vcol.end());
                    vhas.insert(vhas.end(), pc.vhas.begin(), pc.vhas.end());
                }
            }
        apply.emplace(scene, opt, src, pos, vcol, vhas, nrm);
        std::size_t voff = 0, noff = 0;
        for (const auto& slot : pieces) {
            const Piece& pc = slot.value;
            const long long* idx = pc.idx.data();
            for (const Statement& st : pc.statements) {
                apply->apply(st, idx, voff, noff);
                if (st.indexed()) idx += st.count * (st.normals ? 2u : 1u);
            }
            if (pc.error) std::rethrow_exception(pc.error);
            voff += pc.pos.size() / 3;
            noff += pc.nrm.size() / 3;
        }
    }
    apply->finish();
    const std::vector<float>& all_pos = parts == 1 ? pieces[0].value.pos : pos;
    const std::vector<std::uint8_t>& all_vcol = parts == 1 ? pieces[0].value.vcol : vcol;
    for (Mesh& m : scene.meshes)  // point clouds: their colour array may be shorter than their positions
        if (m.topology == Topology::Points && !m.colors.empty()) m.colors.resize(m.vertex_count() * 4, 255);
    // Drop meshes that ended up empty (e.g. only "o" statements) and empty groups.
    std::vector<Mesh> kept;
    for (auto& m : scene.meshes) {
        std::vector<FaceGroup> g;
        for (auto& fg : m.groups)
            if (fg.count) g.push_back(fg);
        m.groups = std::move(g);
        if (m.groups.size() == 1) {
            m.color = m.groups[0].color;
            m.groups.clear();
        }
        if (m.topology == Topology::Points ? !m.positions.empty() : !m.indices.empty()) kept.push_back(std::move(m));
    }
    scene.meshes = std::move(kept);
    if (scene.meshes.empty() && scene.polylines.empty()) {
        // A file of vertices only is a point cloud; a file without vertices is an empty scene.
        if (all_pos.empty()) {
            scene.notes.push_back("no vertices: an empty scene");
            return scene;
        }
        Mesh pts;
        pts.name = "points";
        pts.topology = Topology::Points;
        pts.positions = all_pos;
        pts.colors = all_vcol;
        scene.meshes.push_back(std::move(pts));
    }
    return scene;
}

}  // namespace

const Decoder& obj() {
    static const SimpleDecoder d({"obj", "Wavefront OBJ", {"obj"}}, sniff, decode);
    return d;
}

}  // namespace cadcore::formats
