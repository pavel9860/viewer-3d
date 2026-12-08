// DXF encoder written from the Autodesk DXF Reference (release 2010, $ACADVER AC1024) for the decoder src/formats/dxf.cpp.
// Variants: "ascii" (default; two lines per group, code right-justified in three columns) and "binary" (the AutoCAD binary form:
// the 22 byte sentinel, then per group a 16 bit code and the value in the type of its code: NUL terminated string, f64, i16, i32 or
// i64 little endian). Both write the same groups.
//
// File: HEADER ($ACADVER, $HANDSEED, $INSUNITS), TABLES (LTYPE, LAYER "0", STYLE, APPID, BLOCK_RECORD), BLOCKS (the two layout
// blocks and one block per scene node), ENTITIES (the model space), OBJECTS (the root dictionary). Every record has a unique handle
// (5) and its owner (330), every entity its subclass markers (100). The file is checked by the decoder here only: no AutoCAD
// was available to open it.
//
// Scene mapping (what src/formats/dxf.cpp reads back):
//   - Triangle meshes are MESH entities (R2010): the vertex list (92, 10/20/30) and the face list (93, 90: 3 and the three indices)
//     are written as they are, so vertices stay shared and indices and winding stay exact; counts are 32 bit, so there is no
//     size limit (a polyface mesh holds at most 32767 vertices and faces and would need splitting; 3DFACE repeats every vertex
//     per triangle). An entity has one colour, so a mesh is one MESH per run of triangles of one colour (adjacent equal colours
//     are one run); the vertices of a run are the ones its triangles use, in order of first use (a mesh of one run keeps all).
//     Subdivision level 0, no edges, no creases.
//   - Point clouds (and triangle meshes without triangles) are POINT entities, one per vertex, each with its colour.
//   - Polylines are 3D POLYLINE entities (flag 8) with a VERTEX per point (flag 32) and a SEQEND. A polyline needs two points.
//   - Colours: group 420 (true colour) holds the exact RGB of every entity, group 440 (0x02000000 | alpha) the alpha when it is
//     not 255. Layer 0 for everything.
//   - Coordinates are doubles written as the shortest text that reads back as the same double (std::to_chars); a float is
//     widened first, so it reads back as the same float. Binary: the bits.
//   - Units: $INSUNITS is the unit of Scene::unit_to_mm when the list of the DXF Reference has it, else 4 (millimetres).
//   - The node tree: the decoder makes a node of every block (named like it, holding its meshes) and a node over it of every INSERT
//     (named like the block, with the INSERT's transform). So a scene node is written as an INSERT of the block that holds its
//     geometry and its own INSERTs (its children); the model space is the root. A node that is only the INSERT of its single child
//     (no geometry, the child has no transform and the same name) is that INSERT itself, which is what the decoder gives for
//     every INSERT, so a decoded DXF scene is written back as it was. Nodes with equal name, geometry and children share a block
//     (instances), a block holds one triangle mesh, which has the block's name, and one point cloud named after it + " (points)":
//     a mesh that does not fit its node gets a node of its own.
//   - An INSERT holds a translation, a rotation about the extrusion axis (210, arbitrary axis algorithm) and a scale per axis
//     (41, 42, 43); a node transform that is not of that form (shear, non-orthogonal axes) is not stored.
//   - Names are block names: unique ignoring case, no control characters or < > / \ " : ; ? * | , = `, UTF-8, not empty.
// Not storable, returned as losses (every key is a rule of the format or of its decoder; tests/support/loss_model.cpp has the
// effect of each on the scene):
//   units, node-properties, warnings, normals (the entities have none), vertex-colors (a MESH has one colour: the first corner's),
//   groups (the form the decoder gives back: equal neighbours one group, one run the mesh colour, several runs groups with the
//   default mesh colour), body-kind (the decoder reads triangles as surfaces), point-colors (a point has its entity's colour; the
//   cloud's own colour is not stored), point-mesh-names (the decoder names a cloud after its block), topology (a triangle mesh
//   without triangles is written as points), empty-meshes, polylines (fewer than two points), non-finite (written as 0),
//   unreferenced-meshes / unreferenced-polylines, root-node (the model space has a fixed name and no transform), node-matrix,
//   shared-nodes (an INSERT is one node), mesh-nodes, node-blocks (the INSERT node over the block node), equal-blocks,
//   mesh-instancing (the decoder reads a copy of the geometry per block), name-encoding, name-collisions.
#include <algorithm>
#include <cmath>
#include <cstring>

#include "cadcore/traverse.hpp"
#include "core/parallel.hpp"
#include "encode/common.hpp"
#include "encode/dxf_plan.hpp"
#include "encode/encoders.hpp"
#include "formats/dxf/groups.hpp"

namespace cadcore::enc {
namespace {

using namespace dxf_file;

constexpr std::string_view kSentinel{"AutoCAD Binary DXF\r\n\x1a\0", 22};
constexpr std::size_t kGroup = 48;    // more than any group takes besides the text of a string
constexpr std::size_t kDoubleMax = 32;

// One group in either form, written at d (the caller has reserved the room).
template <bool Bin> struct G {
    static char* code(char* d, int c) {
        if constexpr (Bin) {
            const std::uint16_t v = std::uint16_t(c);
            std::memcpy(d, &v, 2);
            return d + 2;
        } else {
            if (c < 10) d = put_text(d, "  ");
            else if (c < 100) d = put_char(d, ' ');
            return put_char(put_uint(d, std::uint64_t(c)), '\n');
        }
    }
    static char* end(char* d) { return Bin ? put_char(d, '\0') : put_char(d, '\n'); }
    static char* str(char* d, int c, std::string_view s) { return end(put_text(code(d, c), s)); }
    // Integer groups of the code's width in binary (binary_int_bytes).
    static char* uint(char* d, int c, std::uint64_t v) {
        d = code(d, c);
        if constexpr (Bin) {
            switch (formats::autocad::binary_int_bytes(c)) {
                case 4: { const std::uint32_t x = std::uint32_t(v); std::memcpy(d, &x, 4); return d + 4; }
                case 8: std::memcpy(d, &v, 8); return d + 8;
                default: { const std::uint16_t x = std::uint16_t(v); std::memcpy(d, &x, 2); return d + 2; }
            }
        } else {
            return put_char(put_uint(d, v), '\n');
        }
    }
    static char* u32(char* d, int c, std::uint32_t v) {   // codes 90-99, 420-459
        d = code(d, c);
        if constexpr (Bin) {
            std::memcpy(d, &v, 4);
            return d + 4;
        } else {
            return put_char(put_uint(d, v), '\n');
        }
    }
    static char* dbl(char* d, int c, double v) {
        d = code(d, c);
        if constexpr (Bin) {
            std::memcpy(d, &v, 8);
            return d + 8;
        } else {
            return put_char(std::to_chars(d, d + kDoubleMax, v).ptr, '\n');
        }
    }
    static char* hex(char* d, int c, std::uint64_t v) {   // handles: text in both forms
        char tmp[16];
        char* e = tmp + sizeof tmp;
        char* q = e;
        do { *--q = "0123456789ABCDEF"[v & 15]; v >>= 4; } while (v);
        return end(put_text(code(d, c), std::string_view(q, std::size_t(e - q))));
    }
};

// The file as pieces; the small groups of a record collect in `cur_`, large arrays are formatted in ranges on several threads.
template <bool Bin> class Writer {
public:
    using g = G<Bin>;
    explicit Writer(unsigned threads) : threads_(threads), cur_(1 << 16) {
        if constexpr (Bin) pieces_.add(kSentinel);
    }
    unsigned threads() const { return threads_; }
    template <class F> void put(std::size_t bound, F&& f) { cur_.commit(f(cur_.reserve(bound))); }
    void s(int c, std::string_view v) { put(kGroup + v.size(), [&](char* d) { return g::str(d, c, v); }); }
    void u(int c, std::uint64_t v) { put(kGroup, [&](char* d) { return g::uint(d, c, v); }); }
    void d(int c, double v) { put(kGroup, [&](char* d) { return g::dbl(d, c, v); }); }
    void h(int c, std::uint64_t v) { put(kGroup, [&](char* d) { return g::hex(d, c, v); }); }
    void point(int c, double x, double y, double z) { d(c, x); d(c + 10, y); d(c + 20, z); }
    // Items [0, n) formatted by fn(begin, end, buffer): small arrays straight into the current piece, large ones in ranges on several threads.
    template <class F> void array(std::size_t n, std::size_t bytes_per_item, F&& fn) {
        if (n < 2 * kGrain) {
            fn(0, n, cur_);
            return;
        }
        flush();
        pieces_.add(format_ranges(n, bytes_per_item, threads_, fn));
    }
    std::vector<std::uint8_t> finish() {
        flush();
        return pieces_.finish(threads_);
    }

private:
    void flush() {
        if (cur_.size() == 0) return;
        pieces_.add(std::move(cur_));
        cur_ = TextBuf(1 << 16);
    }
    unsigned threads_;
    Pieces pieces_;
    TextBuf cur_;
};

// Handles are consecutive; ranges for the per-vertex entities are taken in one step.
struct Handles {
    std::uint64_t next_ = 1;
    std::uint64_t take(std::uint64_t n = 1) {
        const std::uint64_t h = next_;
        next_ += n;
        return h;
    }
};

constexpr std::uint32_t rgb_of(Color c) { return std::uint32_t(c.r) << 16 | std::uint32_t(c.g) << 8 | c.b; }

template <bool Bin> class Emitter {
public:
    using g = G<Bin>;
    Emitter(const Scene& scene, const Plan& plan, Writer<Bin>& w) : scene_(scene), plan_(plan), w_(w) {}

    void write() {
        header();
        tables();
        blocks();
        w_.s(0, "SECTION");
        w_.s(2, "ENTITIES");
        content(plan_.blocks[0], model_record_);
        w_.s(0, "ENDSEC");
        objects();
        w_.s(0, "EOF");
    }

private:
    // --- sections ------------------------------------------------------------------------------------

    void section(std::string_view name) {
        w_.s(0, "SECTION");
        w_.s(2, name);
    }

    void header() {
        // handles are decided up front: the tables refer to the block records, the blocks to their records
        ltype_table_ = h_.take();
        for (auto& x : ltype_) x = h_.take();
        layer_table_ = h_.take();
        layer_ = h_.take();
        style_table_ = h_.take();
        style_ = h_.take();
        appid_table_ = h_.take();
        appid_ = h_.take();
        record_table_ = h_.take();
        model_record_ = h_.take();
        paper_record_ = h_.take();
        for (std::size_t i = 0; i < plan_.blocks.size(); ++i) record_.push_back(i == 0 ? model_record_ : h_.take());
        std::uint64_t entities = 2 + 2 * (plan_.order.size() + 2);   // the objects, the BLOCK and ENDBLK of every block
        for (const Block& b : plan_.blocks) entities += handles_of(b);
        section("HEADER");
        w_.s(9, "$ACADVER");
        w_.s(1, "AC1024");
        w_.s(9, "$HANDSEED");
        w_.h(5, h_.next_ + entities);
        w_.s(9, "$INSUNITS");
        w_.u(70, std::uint64_t(plan_.insunits));
        w_.s(0, "ENDSEC");
    }

    void table(std::string_view name, std::uint64_t handle, std::uint64_t entries) {
        w_.s(0, "TABLE");
        w_.s(2, name);
        w_.h(5, handle);
        w_.h(330, 0);
        w_.s(100, "AcDbSymbolTable");
        w_.u(70, entries);
    }
    void record(std::string_view type, std::uint64_t handle, std::uint64_t owner, std::string_view marker) {
        w_.s(0, type);
        w_.h(5, handle);
        w_.h(330, owner);
        w_.s(100, "AcDbSymbolTableRecord");
        w_.s(100, marker);
    }

    void tables() {
        section("TABLES");
        table("LTYPE", ltype_table_, 3);
        const char* names[3] = {"ByBlock", "ByLayer", "Continuous"};
        const char* text[3] = {"", "", "Solid line"};
        for (int i = 0; i < 3; ++i) {
            record("LTYPE", ltype_[std::size_t(i)], ltype_table_, "AcDbLinetypeTableRecord");
            w_.s(2, names[i]);
            w_.u(70, 0);
            w_.s(3, text[i]);
            w_.u(72, 65);
            w_.u(73, 0);
            w_.d(40, 0.0);
        }
        w_.s(0, "ENDTAB");
        table("LAYER", layer_table_, 1);
        record("LAYER", layer_, layer_table_, "AcDbLayerTableRecord");
        w_.s(2, "0");
        w_.u(70, 0);
        w_.u(62, 7);
        w_.s(6, "Continuous");
        w_.s(0, "ENDTAB");
        table("STYLE", style_table_, 1);
        record("STYLE", style_, style_table_, "AcDbTextStyleTableRecord");
        w_.s(2, "Standard");
        w_.u(70, 0);
        w_.d(40, 0.0);
        w_.d(41, 1.0);
        w_.d(50, 0.0);
        w_.u(71, 0);
        w_.d(42, 0.2);
        w_.s(3, "txt");
        w_.s(4, "");
        w_.s(0, "ENDTAB");
        table("APPID", appid_table_, 1);
        record("APPID", appid_, appid_table_, "AcDbRegAppTableRecord");
        w_.s(2, "ACAD");
        w_.u(70, 0);
        w_.s(0, "ENDTAB");
        table("BLOCK_RECORD", record_table_, plan_.blocks.size() + 1);
        block_record("*Model_Space", model_record_);
        block_record("*Paper_Space", paper_record_);
        for (std::uint32_t b : plan_.order) block_record(plan_.blocks[b].name, record_[b]);
        w_.s(0, "ENDTAB");
        w_.s(0, "ENDSEC");
    }

    void block_record(std::string_view name, std::uint64_t handle) {
        record("BLOCK_RECORD", handle, record_table_, "AcDbBlockTableRecord");
        w_.s(2, name);
        w_.u(280, 1);
        w_.u(281, 0);
    }

    void block_begin(std::string_view name, std::uint64_t record_handle) {
        w_.s(0, "BLOCK");
        w_.h(5, h_.take());
        w_.h(330, record_handle);
        w_.s(100, "AcDbEntity");
        w_.s(8, "0");
        w_.s(100, "AcDbBlockBegin");
        w_.s(2, name);
        w_.u(70, 0);
        w_.point(10, 0, 0, 0);
        w_.s(3, name);
    }
    void block_end(std::uint64_t record_handle) {
        w_.s(0, "ENDBLK");
        w_.h(5, h_.take());
        w_.h(330, record_handle);
        w_.s(100, "AcDbEntity");
        w_.s(8, "0");
        w_.s(100, "AcDbBlockEnd");
    }

    void blocks() {
        section("BLOCKS");
        block_begin("*Model_Space", model_record_);
        block_end(model_record_);
        block_begin("*Paper_Space", paper_record_);
        block_end(paper_record_);
        for (std::uint32_t b : plan_.order) {
            block_begin(plan_.blocks[b].name, record_[b]);
            content(plan_.blocks[b], record_[b]);
            block_end(record_[b]);
        }
        w_.s(0, "ENDSEC");
    }

    void objects() {
        section("OBJECTS");
        const std::uint64_t root = h_.take(), group = h_.take();
        w_.s(0, "DICTIONARY");
        w_.h(5, root);
        w_.h(330, 0);
        w_.s(100, "AcDbDictionary");
        w_.u(281, 1);
        w_.s(3, "ACAD_GROUP");
        w_.h(350, group);
        w_.s(0, "DICTIONARY");
        w_.h(5, group);
        w_.h(330, root);
        w_.s(100, "AcDbDictionary");
        w_.u(281, 1);
        w_.s(0, "ENDSEC");
    }

    // --- entities --------------------------------------------------------------------------------------

    // The groups every entity opens with, up to and including its colour.
    static char* head(char* d, std::string_view type, std::uint64_t handle, std::uint64_t owner, Color c) {
        d = g::str(d, 0, type);
        d = g::hex(d, 5, handle);
        d = g::hex(d, 330, owner);
        d = g::str(d, 100, "AcDbEntity");
        d = g::str(d, 8, "0");
        d = g::u32(d, 420, rgb_of(c));
        if (c.a != 255) d = g::u32(d, 440, transparency_of(c));
        return d;
    }
    static char* head_plain(char* d, std::string_view type, std::uint64_t handle, std::uint64_t owner) {
        d = g::str(d, 0, type);
        d = g::hex(d, 5, handle);
        d = g::hex(d, 330, owner);
        d = g::str(d, 100, "AcDbEntity");
        return g::str(d, 8, "0");
    }
    static constexpr std::size_t kHead = 8 * kGroup;

    // The handles the entities of a block take.
    std::uint64_t handles_of(const Block& b) const {
        std::uint64_t n = b.inserts.size();
        if (b.tri != kNone) n += plan_.meshes[b.tri].runs.size();
        if (b.pts != kNone) n += scene_.meshes[b.pts].vertex_count();
        for (std::uint32_t li : b.lines) n += scene_.polylines[li].points.size() / 3 + 2;
        return n;
    }

    void content(const Block& b, std::uint64_t owner) {
        if (b.tri != kNone) meshes(b.tri, owner);
        if (b.pts != kNone) points(b.pts, owner);
        for (std::uint32_t li : b.lines) polyline(li, owner);
        for (const Insert& in : b.inserts) insert(in, owner);
    }

    void insert(const Insert& in, std::uint64_t owner) {
        const formats::autocad::InsertPlacement& p = in.place;
        const std::string& name = plan_.blocks[in.block].name;
        w_.put(kHead + name.size() + 12 * kGroup, [&](char* d) {
            d = head_plain(d, "INSERT", h_.take(), owner);
            d = g::str(d, 100, "AcDbBlockReference");
            d = g::str(d, 2, name);
            d = g::dbl(g::dbl(g::dbl(d, 10, p.point.x), 20, p.point.y), 30, p.point.z);
            if (p.sx != 1) d = g::dbl(d, 41, p.sx);
            if (p.sy != 1) d = g::dbl(d, 42, p.sy);
            if (p.sz != 1) d = g::dbl(d, 43, p.sz);
            if (p.rotation != 0) d = g::dbl(d, 50, p.rotation);
            if (p.extrusion.x != 0 || p.extrusion.y != 0 || p.extrusion.z != 1) d = g::dbl(g::dbl(g::dbl(d, 210, p.extrusion.x), 220, p.extrusion.y), 230, p.extrusion.z);
            return d;
        });
    }

    // One MESH of the triangles `idx` (3 per triangle) over the vertices `pos`.
    void mesh_entity(const float* pos, std::size_t nv, const std::uint32_t* idx, std::size_t nt, Color color, std::uint64_t owner) {
        w_.put(kHead + 12 * kGroup, [&](char* d) {
            d = head(d, "MESH", h_.take(), owner, color);
            d = g::str(d, 100, "AcDbSubDMesh");
            d = g::uint(d, 71, 2);      // version
            d = g::uint(d, 72, 0);      // blend crease off
            d = g::uint(d, 91, 0);      // subdivision level 0: the faces as they are
            return g::uint(d, 92, nv);
        });
        w_.array(nv, Bin ? 30 : 80, [&](std::size_t b, std::size_t e, TextBuf& out) {
            for (std::size_t i = b; i < e; ++i) {
                char* d = out.reserve(3 * (4 + kDoubleMax + 1));
                d = g::dbl(g::dbl(g::dbl(d, 10, double(pos[3 * i])), 20, double(pos[3 * i + 1])), 30, double(pos[3 * i + 2]));
                out.commit(d);
            }
        });
        w_.put(kGroup, [&](char* d) { return g::uint(d, 93, 4 * nt); });
        w_.array(nt, Bin ? 24 : 48, [&](std::size_t b, std::size_t e, TextBuf& out) {
            for (std::size_t t = b; t < e; ++t) {
                char* d = g::u32(out.reserve(4 * (4 + 11)), 90, 3);
                d = g::u32(g::u32(g::u32(d, 90, idx[3 * t]), 90, idx[3 * t + 1]), 90, idx[3 * t + 2]);
                out.commit(d);
            }
        });
        w_.put(3 * kGroup, [&](char* d) { return g::uint(g::uint(g::uint(d, 94, 0), 95, 0), 90, 0); });   // no edges, no creases, no overrides
    }

    void meshes(std::uint32_t mi, std::uint64_t owner) {
        const Mesh& m = scene_.meshes[mi];
        const MeshData& d = plan_.meshes[mi];
        if (d.runs.size() == 1) {
            mesh_entity(d.pos, m.vertex_count(), m.indices.data(), m.triangle_count(), d.runs[0].color, owner);
            return;
        }
        // a run takes the vertices its triangles use, in order of first use
        std::vector<std::uint32_t> slot(m.vertex_count(), kNone), used, idx;
        std::vector<float> pos;
        for (const Run& r : d.runs) {
            idx.clear();
            pos.clear();
            for (std::uint32_t k = r.first * 3; k < (r.first + r.count) * 3; ++k) {
                std::uint32_t& s = slot[m.indices[k]];
                if (s == kNone) {
                    s = std::uint32_t(pos.size() / 3);
                    used.push_back(m.indices[k]);
                    pos.insert(pos.end(), d.pos + 3 * std::size_t(m.indices[k]), d.pos + 3 * std::size_t(m.indices[k]) + 3);
                }
                idx.push_back(s);
            }
            mesh_entity(pos.data(), pos.size() / 3, idx.data(), r.count, r.color, owner);
            for (std::uint32_t v : used) slot[v] = kNone;
            used.clear();
        }
    }

    void points(std::uint32_t mi, std::uint64_t owner) {
        const Mesh& m = scene_.meshes[mi];
        const float* pos = plan_.meshes[mi].pos;
        const std::size_t n = m.vertex_count();
        const std::uint64_t first = h_.take(n);
        w_.array(n, Bin ? 160 : 400, [&](std::size_t b, std::size_t e, TextBuf& out) {
            for (std::size_t i = b; i < e; ++i) {
                const Color c = m.colors.empty() ? m.color : Color{m.colors[4 * i], m.colors[4 * i + 1], m.colors[4 * i + 2], m.colors[4 * i + 3]};
                char* d = head(out.reserve(kHead + 6 * kGroup), "POINT", first + i, owner, c);
                d = g::str(d, 100, "AcDbPoint");
                d = g::dbl(g::dbl(g::dbl(d, 10, double(pos[3 * i])), 20, double(pos[3 * i + 1])), 30, double(pos[3 * i + 2]));
                out.commit(d);
            }
        });
    }

    void polyline(std::uint32_t li, std::uint64_t owner) {
        const Polyline& pl = scene_.polylines[li];
        const float* pos = plan_.lines[li].pos;
        const std::size_t n = pl.points.size() / 3;
        const std::uint64_t first = h_.take(n + 2);   // the polyline, its vertices, the SEQEND
        w_.put(kHead + 8 * kGroup, [&](char* d) {
            d = head(d, "POLYLINE", first, owner, pl.color);
            d = g::str(d, 100, "AcDb3dPolyline");
            d = g::uint(d, 66, 1);
            d = g::dbl(g::dbl(g::dbl(d, 10, 0.0), 20, 0.0), 30, 0.0);
            return g::uint(d, 70, 8);
        });
        w_.array(n, Bin ? 160 : 560, [&](std::size_t b, std::size_t e, TextBuf& out) {
            for (std::size_t i = b; i < e; ++i) {
                char* d = head_plain(out.reserve(kHead + 8 * kGroup), "VERTEX", first + 1 + i, owner);
                d = g::str(g::str(d, 100, "AcDbVertex"), 100, "AcDb3dPolylineVertex");
                d = g::dbl(g::dbl(g::dbl(d, 10, double(pos[3 * i])), 20, double(pos[3 * i + 1])), 30, double(pos[3 * i + 2]));
                out.commit(g::uint(d, 70, 32));
            }
        });
        w_.put(kHead, [&](char* d) { return head_plain(d, "SEQEND", first + n + 1, owner); });
    }

    const Scene& scene_;
    const Plan& plan_;
    Writer<Bin>& w_;
    Handles h_;
    std::uint64_t ltype_table_ = 0, layer_table_ = 0, layer_ = 0, style_table_ = 0, style_ = 0, appid_table_ = 0, appid_ = 0, record_table_ = 0, model_record_ = 0, paper_record_ = 0;
    std::uint64_t ltype_[3] = {};
    std::vector<std::uint64_t> record_;   // block record handles, by block
};

template <bool Bin> std::vector<std::uint8_t> write_file(const Scene& scene, const Plan& plan, unsigned threads) {
    Writer<Bin> w(threads);
    Emitter<Bin>(scene, plan, w).write();
    return w.finish();
}

class DxfEncoder final : public Encoder {
public:
    const EncoderInfo& info() const override {
        static const EncoderInfo i{"dxf", "AutoCAD Drawing Exchange Format (R2010: MESH, POINT, 3D POLYLINE, BLOCK / INSERT, true colour)", {"dxf"}, {"ascii", "binary"}};
        return i;
    }

    EncodeResult encode(const Scene& scene, const EncodeOptions& options) const override {
        const bool binary = options.variant == "binary";
        if (!options.variant.empty() && options.variant != "ascii" && !binary) fail(EncodeErrorCode::UnknownVariant, "dxf has no variant '" + options.variant + "'");
        Losses losses;
        const Plan plan = make_plan(scene, losses);
        EncodeResult r;
        r.files.push_back({options.base_name + ".dxf", binary ? write_file<true>(scene, plan, options.threads) : write_file<false>(scene, plan, options.threads)});
        r.losses = losses.take();
        return r;
    }
};

}  // namespace

const Encoder& dxf() {
    static const DxfEncoder e;
    return e;
}

}  // namespace cadcore::enc
