// 3MF encoder written from the 3MF Core Specification 1.4 (the 3D Manufacturing Format) and the Open Packaging Conventions; the
// decoder is src/formats/threemf.cpp.
//
// Package (a zip written by formats/zip_writer.hpp, entries in this order):
//   [Content_Types].xml   defaults for the extensions rels and model
//   _rels/.rels           the StartPart relationship to /3D/3dmodel.model
//   3D/3dmodel.model      the model (UTF-8 XML, core namespace 2015/02)
// Model: <model unit> <resources> [<basematerials>] <object>... </resources> <build> <item>... </build>. The XSD of the
// specification (appendix B.1) fixes the order: property groups first, then objects, and an object comes before the objects
// that use it as a component (producers MUST define an element before they reference it).
//
// Scene mapping (what src/formats/threemf.cpp reads back):
//   - Scene::unit_to_mm is the unit attribute when it is one of the six the specification lists (micron 0.001, millimeter 1,
//     centimeter 10, inch 25.4, foot 304.8, meter 1000), else the file says millimeter.
//   - A triangle mesh with at least one triangle is a mesh object: <vertices> with the coordinates as the shortest decimal
//     text that reads back as the same float (std::to_chars), <triangles> with the indices in order.
//   - The decoder makes a node of every build item and every component: the node has the name of the object it refers to,
//     the transform of the item or component, at most one mesh (the object's) and the components as children. Objects hold
//     a mesh or components, not both (CT_Object). So a node X of the scene is written as
//       a mesh object, referenced directly from X's parent, when X has one mesh, no children and X.name == that mesh's name
//       (X and its mesh are one object, which is what the decoder gives back for every object with a mesh), else
//       an assembly object named X.name whose components are, in order, the mesh objects of X's meshes (each becomes a child
//       node named like its mesh) and then X's children.
//     A mesh object is written once and referenced by every node that uses the mesh, so instances share their data and
//     the decoder reads one mesh for them. An object of a node that has several parents is written once.
//   - Build items are the children of the scene's root. The decoder's root is the implicit node "build" with no transform and
//     no geometry: what the scene's root holds beyond its children moves as in the glTF encoder (loss root-node).
//   - Transforms are the 12 numbers "m00 m01 m02 m10 .. m32" of a 3x4 affine matrix (rows of the specification = columns of
//     Matrix4, 3.3), written as the shortest text that reads back as the same double; the identity is omitted.
//   - Colours: one <basematerials> group lists every distinct colour (displaycolor #RRGGBB or #RRGGBBAA). An object that
//     is not plain default grey has pid/pindex = the colour of the mesh as the decoder reads it back, and a triangle of
//     another colour has p1 = its colour (pid is the object's); the decoder cuts a mesh into groups at every colour change
//     and takes a single colour as the mesh colour.
// Not storable, returned as losses (every key is a rule of the format or of its decoder; see tests/support/loss_model.cpp for
// the effect of each on the scene):
//   units              a factor that is none of the six units
//   node-properties, body-kind, warnings
//   normals            a triangle has no normal in the core specification (normals are not read back either)
//   vertex-colors      a triangle has one colour (p1 of base materials: no gradients, 4.1.4.1); the first corner's is written
//   groups             colour runs in the form the decoder gives back: runs of equal colour are one group, a single run is
//                      the mesh colour, overlapping groups resolve to one colour per triangle
//   degenerate-triangles   a triangle repeats a vertex index (v1, v2, v3 must be distinct, 4.1.4.1)
//   point-clouds       a mesh needs triangles (CT_Triangles has at least one)
//   empty-meshes       a mesh without vertices or without triangles
//   polylines          the core specification has no lines
//   empty-nodes        a node without geometry in it or below it: an object holds a mesh or at least one component
//   mesh-nodes         a node that has several meshes, or a mesh and children, or a mesh of another name than its own gets a child
//                      node per mesh (an object holds a mesh or components, and the name of an object is both its node's and
//                      its mesh's)
//   unnamed-meshes     a mesh without a name is named "object <id>" after its object, the way the decoder names it; the same name
//                      goes to its node when the node is that object (an object has one name)
//   root-node          the root's name (the decoder's root is "build"), transform (folded into its children) and geometry (an
//                      extra last child)
//   node-matrix        a transform that is not a finite 3x4 affine matrix (last row 0 0 0 1) is written as the identity
//   shared-nodes       a node under several parents: the decoder reads one node per parent (the object is written once)
//   unreferenced-meshes / unreferenced-polylines   a build item reaches objects only through the root
//   non-finite         NaN and infinite coordinates (ST_Number has no such value) are written as 0
//   name-encoding      names are UTF-8 and XML 1.0 characters only; every other byte becomes U+FFFD
//   mesh-instancing is not a loss: instances share the mesh object.
#include <algorithm>
#include <cmath>
#include <functional>
#include <map>
#include <unordered_map>

#include "cadcore/traverse.hpp"
#include "core/parallel.hpp"
#include "encode/common.hpp"
#include "encode/encoders.hpp"
#include "formats/zip_writer.hpp"

namespace cadcore::enc {
namespace {

constexpr std::string_view kCoreNamespace = "http://schemas.microsoft.com/3dmanufacturing/core/2015/02";
constexpr int kMaxDepth = 510;   // the decoder stops at 512 levels of components, and a mesh may be one level below its node

struct Unit {
    double mm;
    const char* name;
};
constexpr Unit kUnits[] = {{0.001, "micron"}, {1.0, "millimeter"}, {10.0, "centimeter"}, {25.4, "inch"}, {304.8, "foot"}, {1000.0, "meter"}};

bool is_identity(const Matrix4& m) { return m == kIdentity; }

// A 3x4 affine matrix of finite numbers (3.3: the fourth column is fixed).
bool affine(const Matrix4& m) {
    for (double v : m)
        if (!std::isfinite(v)) return false;
    return m[3] == 0 && m[7] == 0 && m[11] == 0 && m[15] == 1;
}

// --- text ---------------------------------------------------------------------------------------------

void put_u(std::string& out, std::uint64_t v) {
    char b[kUintMax];
    out.append(b, put_uint(b, v));
}

// An attribute value: & < > " escaped; tab, line feed and carriage return as character references (a parser turns literal ones
// into spaces); every byte that is not part of a well-formed UTF-8 sequence of a character XML 1.0 allows (production Char:
// #x9 | #xA | #xD | [#x20-#xD7FF] | [#xE000-#xFFFD] | [#x10000-#x10FFFF]) becomes U+FFFD. Returns whether any did.
bool put_attr(std::string& out, const std::string& s) {
    bool bad = false;
    for (std::size_t i = 0; i < s.size();) {
        const unsigned char c = static_cast<unsigned char>(s[i]);
        if (c < 0x80) {
            if (c == '&') out += "&amp;";
            else if (c == '<') out += "&lt;";
            else if (c == '>') out += "&gt;";
            else if (c == '"') out += "&quot;";
            else if (c == '\t') out += "&#9;";
            else if (c == '\n') out += "&#10;";
            else if (c == '\r') out += "&#13;";
            else if (c < 0x20) { out += "\xEF\xBF\xBD"; bad = true; }
            else out += char(c);
            ++i;
            continue;
        }
        unsigned cp;
        const std::size_t n = utf8_sequence(s, i, cp);
        const bool ok = n != 0 && cp != 0xFFFE && cp != 0xFFFF;
        if (ok) { out.append(s, i, n); i += n; }
        else { out += "\xEF\xBF\xBD"; bad = true; ++i; }
    }
    return bad;
}

void put_transform(std::string& out, const Matrix4& m) {
    out += " transform=\"";
    static constexpr int order[12] = {0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14};
    for (int k = 0; k < 12; ++k) {
        if (k) out += ' ';
        char b[40];
        out.append(b, std::to_chars(b, b + sizeof b, m[std::size_t(order[k])]).ptr);
    }
    out += '"';
}

void put_color(std::string& out, Color c) {
    static const char* hex = "0123456789ABCDEF";
    out += '#';
    const std::uint8_t ch[4] = {c.r, c.g, c.b, c.a};
    for (int k = 0; k < (c.a == 255 ? 3 : 4); ++k) { out += hex[ch[k] >> 4]; out += hex[ch[k] & 15]; }
}

std::uint32_t color_key(Color c) { return std::uint32_t(c.r) << 24 | std::uint32_t(c.g) << 16 | std::uint32_t(c.b) << 8 | c.a; }

// --- plan ---------------------------------------------------------------------------------------------

// A mesh as the decoder reads it back: the runs of one colour (adjacent equal colours merged) and the default colour of its object.
struct MeshPlan {
    std::uint32_t id = 0;                // object id
    std::string name;                    // the object's name (never empty)
    std::vector<Run> runs;               // every triangle, merged
    bool coloured = false;               // the object has pid / pindex
    std::uint32_t default_index = 0;     // colour of the object, an index into the colour table
    std::vector<std::uint32_t> prop;     // per triangle: the colour index to write as p1, kNone for the object's colour (empty without runs)
    bool groups_differ = false;          // the decoder gives the mesh back with other groups or another mesh colour
    std::size_t non_finite = 0;
    std::vector<float> positions;        // copy with the non-finite values set to 0, only for a mesh that has some
    const float* pos = nullptr;
};
constexpr std::uint32_t kNone = 0xFFFFFFFFu;

struct PlanNode {
    std::string name;
    Matrix4 transform = kIdentity;           // as written
    std::vector<std::uint32_t> meshes;       // written meshes in order
    std::vector<std::uint32_t> kids;         // non-empty children (plan nodes)
    int state = 0;                           // 0 new, 1 non-empty, 2 empty
    bool leaf = false;                       // the node is its mesh's object
    std::uint32_t object = 0;                // assembly objects: the id
    bool defined = false;
};

struct Item {
    std::uint32_t node;
    Matrix4 transform;
};

class ThreemfEncoder final : public Encoder {
public:
    const EncoderInfo& info() const override {
        static const EncoderInfo i{"3mf", "3D Manufacturing Format (3MF core: meshes, components, build items, base materials)", {"3mf"}, {}};
        return i;
    }

    EncodeResult encode(const Scene& scene, const EncodeOptions& options) const override {
        if (!options.variant.empty()) fail(EncodeErrorCode::UnknownVariant, "3mf has no variant '" + options.variant + "'");
        validate(scene);
        Losses losses;
        Planner p(scene, losses);
        p.run();
        p.colours(options.threads);

        // ---- model.xml
        Pieces model;
        std::string head = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"";
        const Unit* unit = &kUnits[1];
        for (const Unit& u : kUnits)
            if (scene.unit_to_mm == u.mm) unit = &u;
        if (scene.unit_to_mm != unit->mm) losses.add("units", "coordinates are in units of " + std::to_string(scene.unit_to_mm) + " mm; 3MF units are micron, millimeter, centimeter, inch, foot and meter");
        head += unit->name;
        head += "\" xmlns=\"";
        head += kCoreNamespace;
        head += "\">\n<resources>\n";
        if (!p.palette.empty()) {
            head += "<basematerials id=\"";
            put_u(head, p.palette_id);
            head += "\">\n";
            for (std::size_t i = 0; i < p.palette.size(); ++i) {
                head += "<base name=\"c";
                put_u(head, i);
                head += "\" displaycolor=\"";
                put_color(head, p.palette[i]);
                head += "\"/>\n";
            }
            head += "</basematerials>\n";
        }
        model.add(std::move(head));
        bool bad_name = false;
        for (std::uint32_t mi : p.mesh_order) write_mesh(model, scene, p, mi, options.threads, bad_name);
        for (std::uint32_t x : p.assembly_order) {
            const PlanNode& n = p.nodes[x];
            std::string s = "<object id=\"";
            put_u(s, n.object);
            s += '"';
            if (!n.name.empty()) {
                s += " name=\"";
                bad_name |= put_attr(s, n.name);
                s += '"';
            }
            s += ">\n<components>\n";
            for (std::uint32_t mi : n.meshes) component(s, p.meshes.at(mi).id, kIdentity);
            for (std::uint32_t c : n.kids) component(s, p.object_of(c), p.nodes[c].transform);
            s += "</components>\n</object>\n";
            model.add(std::move(s));
        }
        std::string tail = "</resources>\n<build>\n";
        for (const Item& it : p.items) {
            tail += "<item objectid=\"";
            put_u(tail, p.object_of(it.node));
            tail += '"';
            if (!is_identity(it.transform)) put_transform(tail, it.transform);
            tail += "/>\n";
        }
        tail += "</build>\n</model>\n";
        model.add(std::move(tail));
        if (bad_name) losses.add("name-encoding", "names that are not UTF-8 text of XML 1.0 characters had those bytes replaced by U+FFFD");
        p.report();

        // ---- package
        const std::vector<std::uint8_t> model_bytes = model.finish(options.threads);
        static const std::string content_types =
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">"
            "<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>"
            "<Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/></Types>";
        static const std::string rels =
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">"
            "<Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/></Relationships>";
        auto view = [](const std::string& s) { return ByteView(s.data(), s.size()); };
        formats::ZipOptions z;
        z.threads = options.threads;
        z.level = 4;   // lazy matching with short chains: 3 times the speed of level 6 for 2 % more bytes on model text
        EncodeResult r;
        r.files.push_back({options.base_name + ".3mf",
                           formats::write_zip({{"[Content_Types].xml", view(content_types), formats::ZipMethod::Smallest},
                                               {"_rels/.rels", view(rels), formats::ZipMethod::Smallest},
                                               {"3D/3dmodel.model", ByteView(model_bytes.data(), model_bytes.size()), formats::ZipMethod::Smallest}},
                                              z)});
        r.losses = losses.take();
        return r;
    }

private:
    static void component(std::string& s, std::uint32_t object, const Matrix4& t) {
        s += "<component objectid=\"";
        put_u(s, object);
        s += '"';
        if (!is_identity(t)) put_transform(s, t);
        s += "/>\n";
    }

    // Everything decided before any text is written: which nodes and meshes are written and in what form, the object ids, the
    // colour table; the losses that follow from it.
    class Planner {
    public:
        Planner(const Scene& scene, Losses& losses) : scene_(scene), losses_(losses), mesh_class_(scene.meshes.size(), 0), line_used_(scene.polylines.size(), 0) {}

        std::vector<PlanNode> nodes;
        std::vector<Item> items;
        std::map<std::uint32_t, MeshPlan> meshes;      // by scene mesh index, the written ones
        std::vector<std::uint32_t> mesh_order;         // by first use: the mesh objects are numbered 1..
        std::vector<std::uint32_t> assembly_order;     // plan nodes, children before parents
        std::vector<Color> palette;
        std::uint32_t palette_id = 0;

        // The mesh as it is written: the source without the triangles that repeat a vertex (3MF: v1, v2, v3 are distinct).
        const Mesh& mesh(std::uint32_t mi) const {
            const auto it = filtered_.find(mi);
            return it == filtered_.end() ? scene_.meshes[mi] : it->second;
        }

        std::uint32_t object_of(std::uint32_t node) const { return nodes[node].leaf ? meshes.at(nodes[node].meshes[0]).id : nodes[node].object; }

        void run() {
            const std::uint32_t n = std::uint32_t(scene_.nodes.size());
            nodes.assign(std::size_t(n) + 1, PlanNode{});   // the last is the root's own geometry as a node
            Node virtual_root;
            const Node* root;
            if (scene_.nodes.empty()) {
                for (std::uint32_t i = 0; i < scene_.meshes.size(); ++i) virtual_root.meshes.push_back(i);
                for (std::uint32_t i = 0; i < scene_.polylines.size(); ++i) virtual_root.polylines.push_back(i);
                root = &virtual_root;
            } else {
                root = &scene_.nodes[0];
            }
            const bool has_nodes = !scene_.nodes.empty();
            if (has_nodes && !root->properties.empty()) ++with_properties_;
            // the root's children are the build items, the root's transform moves into their transforms
            if (has_nodes) {
                for (std::uint32_t c : root->children)
                    if (analyze(c, 0)) items.push_back({c, folded(root->transform, scene_.nodes[c].transform)});
            }
            // the root's geometry is a node of its own, the last item
            PlanNode& payload = nodes[n];
            payload.name = root->name;
            payload.transform = matrix(root->transform);
            note_geometry(*root, payload);
            const bool geometry = !root->meshes.empty() || !root->polylines.empty();
            if (!payload.meshes.empty()) {
                payload.state = 1;
                decide(n);
                items.push_back({n, payload.transform});
            } else if (geometry) {
                ++empty_nodes_;   // the root's geometry holds nothing a file can hold
            }
            if (geometry || !is_identity(root->transform) || !has_nodes || root->name != "build")
                losses_.add("root-node", "the root node's " + std::string(geometry ? "geometry is an extra last build item; " : "") +
                                             "name, transform (applied to its children) and geometry have no counterpart in a 3MF build (its root is \"build\")");
            // numbering: mesh objects in the order the decoder first meets them, then the assemblies, children first
            std::vector<char> seen(nodes.size(), 0);
            for (const Item& it : items) number(it.node, seen);
            const auto k = std::uint32_t(mesh_order.size());
            std::uint32_t next = k + 1;
            for (const Item& it : items) define(it.node, next);
            palette_id = next;
        }

        // Runs, colour table, finite coordinates; in parallel over meshes.
        void colours(unsigned threads) {
            std::vector<std::function<void()>> tasks;
            for (std::uint32_t mi : mesh_order) {
                MeshPlan& q = meshes.at(mi);
                tasks.push_back([&, mi] { prepare(scene_.meshes[mi], mesh(mi), q); });
            }
            run_all(tasks, threads);
            std::unordered_map<std::uint32_t, std::uint32_t> index;
            auto colour = [&](Color c) {
                auto it = index.find(color_key(c));
                if (it == index.end()) {
                    it = index.emplace(color_key(c), std::uint32_t(palette.size())).first;
                    palette.push_back(c);
                }
                return it->second;
            };
            for (std::uint32_t mi : mesh_order) {
                MeshPlan& q = meshes.at(mi);
                const Mesh& m = mesh(mi);
                if (!q.coloured) continue;
                const Color dc = q.runs.size() == 1 ? q.runs[0].color : m.color;
                q.default_index = colour(dc);
                if (q.runs.size() == 1) continue;
                q.prop.assign(m.triangle_count(), kNone);
                for (const Run& r : q.runs)
                    if (!(r.color == dc)) std::fill(q.prop.begin() + r.first, q.prop.begin() + r.first + r.count, colour(r.color));
            }
        }

        // The losses that need the whole plan.
        void report() {
            std::size_t non_finite = 0, normals = 0, vertex_colors = 0, groups = 0, kinds = 0, unnamed = 0;
            for (std::uint32_t mi : mesh_order) {
                const Mesh& m = scene_.meshes[mi];
                const MeshPlan& q = meshes.at(mi);
                non_finite += q.non_finite;
                normals += !m.normals.empty();
                vertex_colors += !m.colors.empty();
                groups += q.groups_differ;
                kinds += m.kind != BodyKind::Unknown;
                unnamed += m.name.empty();
            }
            if (non_finite) losses_.add("non-finite", std::to_string(non_finite) + " NaN or infinite coordinates written as 0 (ST_Number has no such value)");
            if (normals) losses_.add("normals", std::to_string(normals) + " meshes have normals; the core specification has none");
            if (vertex_colors) losses_.add("vertex-colors", std::to_string(vertex_colors) + " meshes have vertex colours; a triangle has one colour, its first corner's is written");
            if (groups) losses_.add("groups", std::to_string(groups) + " meshes have face groups the decoder gives back in another form (equal neighbours merged, a single run as the mesh colour, overlaps resolved)");
            if (kinds) losses_.add("body-kind", std::to_string(kinds) + " meshes are marked solid or surface, not stored");
            if (unnamed) losses_.add("unnamed-meshes", std::to_string(unnamed) + " meshes without a name are named \"object <id>\"");
            if (degenerate_) losses_.add("degenerate-triangles", std::to_string(degenerate_) + " triangles with a repeated vertex index not written (3MF: v1, v2 and v3 must be distinct)");
            if (point_clouds_) losses_.add("point-clouds", std::to_string(point_clouds_) + " point clouds not written (a mesh needs triangles)");
            if (empty_meshes_) losses_.add("empty-meshes", std::to_string(empty_meshes_) + " meshes without vertices or without triangles not written");
            if (bad_matrix_) losses_.add("node-matrix", std::to_string(bad_matrix_) + " transforms are not finite 3x4 affine matrices (3MF); written as the identity");
            if (copies_) losses_.add("shared-nodes", std::to_string(copies_) + " nodes under several parents are read back once per parent (the object is written once)");
            if (empty_nodes_) losses_.add("empty-nodes", std::to_string(empty_nodes_) + " nodes without geometry in them or below them not written (an object holds a mesh or components)");
            if (mesh_nodes_) losses_.add("mesh-nodes", std::to_string(mesh_nodes_) + " nodes with several meshes, or a mesh and children, or a mesh of another name get a child node per mesh");
            if (with_properties_) losses_.add("node-properties", std::to_string(with_properties_) + " nodes carry named properties, not stored");
            std::size_t lines = 0;
            for (char c : line_used_) lines += c;
            if (lines) losses_.add("polylines", std::to_string(lines) + " polylines not written (the core specification has no lines)");
            const auto unused = std::count(mesh_class_.begin(), mesh_class_.end(), 0);
            if (unused) losses_.add("unreferenced-meshes", std::to_string(unused) + " meshes are not reachable from the root node and were not written");
            const auto lines_unused = std::count(line_used_.begin(), line_used_.end(), 0);
            if (lines_unused) losses_.add("unreferenced-polylines", std::to_string(lines_unused) + " polylines are not reachable from the root node and were not written");
            if (!scene_.warnings.empty()) losses_.add("warnings", std::to_string(scene_.warnings.size()) + " warnings of the scene are not stored; first: " + scene_.warnings.front());
        }

    private:
        Matrix4 matrix(const Matrix4& m) {
            if (affine(m)) return m;
            ++bad_matrix_;
            return kIdentity;
        }
        // A root child's transform with the root's applied: the build has no root transform of its own. Counted as lost only when
        // the child's own was fine.
        Matrix4 folded(const Matrix4& root, const Matrix4& child) {
            if (is_identity(root)) return nodes_transform_of(child);
            const Matrix4 w = multiply(root, child);
            if (affine(w)) return w;
            if (affine(child)) ++bad_matrix_;
            return kIdentity;
        }
        Matrix4 nodes_transform_of(const Matrix4& raw) { return affine(raw) ? raw : kIdentity; }

        // The meshes of a scene node that are written, and the bookkeeping of those that are not.
        void note_geometry(const Node& src, PlanNode& out) {
            for (std::uint32_t mi : src.meshes) {
                const bool first = mesh_class_[mi] == 0;
                if (first) drop_degenerate(mi);
                const Mesh& m = mesh(mi);
                const bool writable = m.topology == Topology::Triangles && !m.indices.empty();
                mesh_class_[mi] = writable ? 1 : m.topology == Topology::Points && !m.positions.empty() ? 2 : 3;
                if (first && mesh_class_[mi] == 2) ++point_clouds_;
                if (first && mesh_class_[mi] == 3) ++empty_meshes_;
                if (writable) out.meshes.push_back(mi);
            }
            for (std::uint32_t li : src.polylines) line_used_[li] = 1;
        }

        // Triangles with two equal indices are not written; the groups follow the triangles that remain.
        void drop_degenerate(std::uint32_t mi) {
            const Mesh& m = scene_.meshes[mi];
            if (m.topology != Topology::Triangles) return;
            const std::size_t nt = m.triangle_count();
            std::vector<std::uint32_t> before(nt + 1, 0);   // before[t]: triangles kept among the first t
            for (std::size_t t = 0; t < nt; ++t) {
                const std::uint32_t a = m.indices[t * 3], b = m.indices[t * 3 + 1], c = m.indices[t * 3 + 2];
                before[t + 1] = before[t] + (a != b && b != c && a != c);
            }
            if (before[nt] == nt) return;
            degenerate_ += nt - before[nt];
            Mesh f;
            f.colors = m.colors;
            f.color = m.color;
            for (std::size_t t = 0; t < nt; ++t)
                if (before[t + 1] != before[t]) f.indices.insert(f.indices.end(), m.indices.begin() + std::ptrdiff_t(t * 3), m.indices.begin() + std::ptrdiff_t(t * 3 + 3));
            for (const FaceGroup& g : m.groups) f.groups.push_back({before[g.first], before[g.first + g.count] - before[g.first], g.color});
            filtered_.emplace(mi, std::move(f));
        }

        // Plan node of scene node x; true when it is written. Children are analysed first.
        bool analyze(std::uint32_t x, int depth) {
            if (depth > kMaxDepth) fail(EncodeErrorCode::InvalidScene, "node tree deeper than " + std::to_string(kMaxDepth) + " (cycle?)");
            PlanNode& n = nodes[x];
            if (n.state != 0) {
                if (n.state == 1) ++copies_;
                return n.state == 1;
            }
            const Node& src = scene_.nodes[x];
            if (!src.properties.empty()) ++with_properties_;
            n.name = src.name;
            n.transform = matrix(src.transform);
            note_geometry(src, n);
            std::vector<std::uint32_t> kids;
            for (std::uint32_t c : src.children)
                if (analyze(c, depth + 1)) kids.push_back(c);
            n.kids = std::move(kids);
            if (n.meshes.empty() && n.kids.empty()) {
                n.state = 2;
                ++empty_nodes_;
                return false;
            }
            n.state = 1;
            decide(x);
            return true;
        }

        // A node is its mesh's object when it has that mesh only and the object's name serves both.
        void decide(std::uint32_t x) {
            PlanNode& n = nodes[x];
            n.leaf = n.meshes.size() == 1 && n.kids.empty() && n.name == scene_.meshes[n.meshes[0]].name;
            if (!n.leaf && !n.meshes.empty()) ++mesh_nodes_;
        }

        void number(std::uint32_t x, std::vector<char>& seen) {
            if (seen[x]) return;
            seen[x] = 1;
            for (std::uint32_t mi : nodes[x].meshes)
                if (!meshes.count(mi)) {
                    MeshPlan& q = meshes[mi];
                    q.id = std::uint32_t(mesh_order.size()) + 1;
                    q.name = scene_.meshes[mi].name.empty() ? "object " + std::to_string(q.id) : scene_.meshes[mi].name;
                    mesh_order.push_back(mi);
                }
            for (std::uint32_t c : nodes[x].kids) number(c, seen);
        }

        void define(std::uint32_t x, std::uint32_t& next) {
            PlanNode& n = nodes[x];
            if (n.defined) return;
            n.defined = true;
            for (std::uint32_t c : n.kids) define(c, next);
            if (!n.leaf) {
                n.object = next++;
                assembly_order.push_back(x);
            }
        }

        // Runs of equal colour of a mesh as the decoder gives them back, and whether its groups differ from that form.
        void prepare(const Mesh& src, const Mesh& m, MeshPlan& q) {
            bool varying;
            const std::vector<Color> per = triangle_colors(m, varying);
            for (std::uint32_t t = 0; t < per.size(); ++t) {
                if (!q.runs.empty() && q.runs.back().color == per[t]) ++q.runs.back().count;
                else q.runs.push_back({t, 1, per[t]});
            }
            q.coloured = !(q.runs.size() == 1 && q.runs[0].color == kDefaultColor);
            // the form the decoder gives back: one run is the mesh colour (no groups), several runs are groups and the mesh colour is kept
            if (has_vertex_colors(m)) {
                q.groups_differ = q.runs.size() == 1;   // the first corners' runs are the source's groups after the vertex-colors loss
            } else if (q.runs.size() == 1) {
                q.groups_differ = !m.groups.empty() || !(m.color == q.runs[0].color);
            } else {
                q.groups_differ = m.groups.size() != q.runs.size();
                for (std::size_t i = 0; !q.groups_differ && i < q.runs.size(); ++i)
                    q.groups_differ = m.groups[i].first != q.runs[i].first || m.groups[i].count != q.runs[i].count || !(m.groups[i].color == q.runs[i].color);
            }
            const float* d = src.positions.data();
            std::size_t bad = 0;
            for (float f : src.positions) bad += !std::isfinite(f);
            if (bad) {
                q.positions = src.positions;
                for (float& f : q.positions)
                    if (!std::isfinite(f)) f = 0.0f;
                d = q.positions.data();
            }
            q.non_finite = bad;
            q.pos = d;
        }

        const Scene& scene_;
        Losses& losses_;
        std::map<std::uint32_t, Mesh> filtered_;
        std::vector<char> mesh_class_;   // 0 not reached, 1 written, 2 point cloud, 3 without vertices or triangles
        std::vector<char> line_used_;
        std::size_t copies_ = 0, bad_matrix_ = 0, with_properties_ = 0, empty_nodes_ = 0, mesh_nodes_ = 0, degenerate_ = 0, point_clouds_ = 0, empty_meshes_ = 0;
    };

    static void write_mesh(Pieces& model, const Scene& scene, Planner& p, std::uint32_t mi, unsigned threads, bool& bad_name) {
        const Mesh& m = p.mesh(mi);
        const MeshPlan& q = p.meshes.at(mi);
        std::string s = "<object id=\"";
        put_u(s, q.id);
        s += "\" name=\"";
        bad_name |= put_attr(s, q.name);
        s += '"';
        if (q.coloured) {
            s += " pid=\"";
            put_u(s, p.palette_id);
            s += "\" pindex=\"";
            put_u(s, q.default_index);
            s += '"';
        }
        s += ">\n<mesh>\n<vertices>\n";
        model.add(std::move(s));
        const std::size_t nv = scene.meshes[mi].vertex_count(), nt = m.triangle_count();
        const float* pos = q.pos;
        model.add(format_ranges(nv, 112, threads, [&](std::size_t b, std::size_t e, TextBuf& out) {
            for (std::size_t i = b; i < e; ++i) {
                char* d = put_text(out.reserve(128), "<vertex x=\"");
                d = put_float(d, pos[i * 3]);
                d = put_float(put_text(d, "\" y=\""), pos[i * 3 + 1]);
                d = put_float(put_text(d, "\" z=\""), pos[i * 3 + 2]);
                out.commit(put_text(d, "\"/>\n"));
            }
        }));
        model.add("</vertices>\n<triangles>\n");
        model.add(format_ranges(nt, 80, threads, [&](std::size_t b, std::size_t e, TextBuf& out) {
            for (std::size_t t = b; t < e; ++t) {
                char* d = put_uint(put_text(out.reserve(160), "<triangle v1=\""), m.indices[t * 3]);
                d = put_uint(put_text(d, "\" v2=\""), m.indices[t * 3 + 1]);
                d = put_uint(put_text(d, "\" v3=\""), m.indices[t * 3 + 2]);
                if (!q.prop.empty() && q.prop[t] != kNone) d = put_uint(put_text(d, "\" p1=\""), q.prop[t]);
                out.commit(put_text(d, "\"/>\n"));
            }
        }));
        model.add("</triangles>\n</mesh>\n</object>\n");
    }
};

}  // namespace

const Encoder& threemf() {
    static const ThreemfEncoder e;
    return e;
}

}  // namespace cadcore::enc
