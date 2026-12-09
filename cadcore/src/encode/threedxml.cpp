// 3D XML encoder (CATIA V5 3DXML 4.3); the decoder is src/formats/threedxml.cpp. Two variants, as the corpus archives write
// representations:
//   xml (default)  XML-tessellated representations (ReferenceRep format="TESSELLATED" version="1.2")
//   uvr            binary representations (format="UVR" version="1.0"): a V5_CFV3 store (formats/catia/uvr_document.hpp;
//                  encode/cgr_store.cpp) whose Skeleton stream holds the tessellation in the CFV3 grammar
//                  (formats/catia/tessellation.hpp; encode/cgr_scene.cpp)
// Everything below holds for both variants unless a variant is named.
//
// Archive (a zip written by formats/zip_writer.hpp), entries in the order of the corpus archives: the representation files
// (<name>.3DRep), Manifest.xml (<Root> names the product structure file, <WithAuthoringData>false), then the product structure
// file <base_name>.3dxml:
//   <Model_3dxml> <Header> SchemaVersion 4.3, Title, Generator </Header>
//   <ProductStructure root="1"> Reference3D / Instance3D / ReferenceRep / InstanceRep </ProductStructure>
// xml: every ReferenceRep has format="TESSELLATED" version="1.2" and an XML representation file:
//   <XMLRepresentation version="1.2"> <Root xsi:type="BagRepType"> one Rep xsi:type="PolygonalRepType" per mesh
//   ([SurfaceAttributes/Color] the mesh colour, Faces/Face triangles="..." with SurfaceAttributes/Color per colour run,
//   VertexBuffer Positions / Normals as "x y z,x y z"), then one PolygonalRepType per run of polylines of one colour
//   (Edges: LineAttributes/Color, Polyline vertices="x y z,..."; an empty VertexBuffer).
// uvr: every ReferenceRep has format="UVR" version="1.0" and a binary representation file: the root frame over one group node
//   per polyline node (the representation's polylines, explicit points, one group per run of one colour, 255 runs a node)
//   and per geometry node (one per mesh: its points, x y z as f32 bit for bit, the per-point normal block, one face per colour
//   run, as triangle strips, each face flagged solid or not; the node lead 0x30 for a solid, 0x20 otherwise).
// The layout (element order, attribute spelling, the PLM_ExternalID / V_discipline / V_usage / V_nature of ReferenceReps,
// RelativeMatrix on every Instance3D) follows the CATIA V5 archives of the corpus. Numbers are the shortest text that reads back
// as the same float (coordinates, normals, colours as c / 255) or double (matrices); non-finite floats are the XML Schema
// lexical forms INF, -INF and NaN.
//
// Scene mapping (what the decoder gives back). The decoder's root node is the root Reference3D's name over that reference; a
// Reference3D is a node with no transform and no geometry whose children are its Instance3Ds and InstanceReps in file order;
// an Instance3D is a node with a name and a transform over its reference; a ReferenceRep is a node with the representation's
// meshes and polylines, shared by its InstanceReps. A scene node X is written by its position:
//   root       when node 0 has no transform and no geometry, exactly one child Y and Y's name, the root reference stands for
//              Y; otherwise for node 0 itself (loss root-node).
//   reference  (the root reference, or the only child of an instance) a node without transform or geometry is a Reference3D
//              whose items are its children as children of a reference; any other node X is a Reference3D of X's name whose
//              one item is X as a child of a reference (loss reference-nodes).
//   child of a reference
//              a leaf without transform is an InstanceRep of the ReferenceRep of X (its name, meshes and polylines; one per
//              node); any other node is an Instance3D of X's name and transform, of the reference standing for its only child
//              when X has no geometry and one child, else of a Reference3D of X's name holding X's geometry as a
//              ReferenceRep (when it has some) and X's children (loss reference-nodes).
//   A Reference3D and a ReferenceRep are written once per node and shared; an Instance3D is one node per occurrence, so a node
//   reached by several instance occurrences, or both as a reference (without transform or geometry) and as a child of a
//   reference, comes back as several nodes (loss shared-nodes).
//   Meshes: a mesh written in several representations (or twice in one) comes back as one mesh per occurrence
//   (mesh-instancing); the decoder names a mesh after its representation file: a representation whose written meshes all have
//   one name N that is a file name of the form <name>.3DRep (printable ASCII without / \ : * ? " < > | # %) is the file N
//   (first claim in writing order; xml only: uvr stores no mesh name, so a claim would not survive a decode), every other one rep_base(<its node's name>)[_2, _3, ...].3DRep (mesh-file-names when a name
//   changes); representations are written depth first from the root reference, the order the decoder reads them in.
// Not storable, returned as losses (tests/support/loss_model.cpp models each):
//   root-node, reference-nodes, shared-nodes, mesh-instancing, mesh-file-names (xml)   the structure above
//   node-matrix        a transform that is not a finite 3x4 affine matrix is the identity (decided before the positions)
//   name-encoding      names are XML 1.0 text (encode/common.hpp xml_chars)
//   node-properties, units (the format has no unit field: millimetres), warnings
//   body-kind          xml: the decoder reads no solid flag; uvr: an unmarked mesh (BodyKind::Unknown) comes back as a surface
//   vertex-colors      a face has one colour: a triangle takes its first corner's
//   groups             faces are the colour runs (encode/common.hpp colour_runs): groups in order, gaps in the mesh colour
//   empty-meshes, point-clouds, unreferenced-vertices   a mesh without vertices, of points, or without triangles has no Face
//   unreferenced-meshes / unreferenced-polylines        geometry is reached through representations only
// uvr only:
//   mesh-names         the decoder names a mesh after its representation file and node offset (not mesh-file-names)
//   mesh-color         a mesh's colour is read back as its first face's
//   normal-quantization  normals are the CFV3 normal block: the largest component's axis and sign, the other two truncated
//                      to 1/32767 (tess::encode_normal), read back as unit vectors
//   degenerate-triangles  a triangle that repeats a point index: the decoder drops it (and a face left without triangles)
//   unreferenced-vertices also a mesh whose every triangle is degenerate: a geometry node needs faces to be read
//   non-finite         NaN and infinite coordinates (the decoder refuses them) are written as 0
//   Not written, by design: the SurfacicReps stream (CATIA's analytic B-rep keyed by B-rep persistent tags, not derived
//   from a mesh; the corpus representation without tessellation has none) and so every node's offset into it is 0; the
//   time stamps and the root storage's name are fixed (encode/cgr_store.hpp); a representation without geometry is a
//   Skeleton without nodes, which the decoder reports as "representation '<file>' holds no tessellation" (a warning of
//   the decoded scene, as for the corpus representation without tessellation).
#include <algorithm>
#include <charconv>
#include <cmath>
#include <deque>
#include <map>
#include <set>

#include "core/parallel.hpp"
#include "encode/cgr_scene.hpp"
#include "encode/cgr_store.hpp"
#include "encode/common.hpp"
#include "encode/encoders.hpp"
#include "formats/zip_writer.hpp"

namespace cadcore::enc {
namespace {

constexpr int kMaxDepth = 512;
constexpr std::string_view kNamespaces =
    " xmlns=\"http://www.3ds.com/xsd/3DXML\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"";
constexpr std::string_view kRepExtension = ".3DRep";

bool affine(const Matrix4& m) {
    for (double v : m)
        if (!std::isfinite(v)) return false;
    return m[3] == 0 && m[7] == 0 && m[11] == 0 && m[15] == 1;
}

// The file name base of a representation named `name`: its bytes, those a file name may not hold ('/', '\\', ':', '*',
// '?', '"', '<', '>', '|', '#', '%', controls and non-ASCII) as '_', after "rep" when empty or led by a space or a dot.
// It depends on the name only, so a decoded archive (whose representation nodes carry these names) is written again with
// the same files.
std::string rep_base(const std::string& name) {
    std::string b = name.empty() || name.front() == ' ' || name.front() == '.' ? "rep" + name : name;
    for (char& c : b)
        if (c < 0x20 || c > 0x7e || std::string_view("/\\:*?\"<>|#%").find(c) != std::string_view::npos) c = '_';
    return b;
}

// A representation file name a mesh name may claim.
bool rep_file_name(const std::string& s) {
    if (s.size() <= kRepExtension.size() || s.compare(s.size() - kRepExtension.size(), kRepExtension.size(), kRepExtension) != 0) return false;
    if (s.front() == ' ' || s.front() == '.') return false;
    for (char c : s)
        if (c < 0x20 || c > 0x7e || std::string_view("/\\:*?\"<>|#%").find(c) != std::string_view::npos) return false;
    return true;
}

void put_float(std::string& out, float v) {
    if (std::isnan(v)) { out += "NaN"; return; }
    if (std::isinf(v)) { out += v < 0 ? "-INF" : "INF"; return; }
    char b[kFloatMax];
    out.append(b, enc::put_float(b, v));
}

void put_double(std::string& out, double v) {
    char b[40];
    out.append(b, std::to_chars(b, b + sizeof b, v).ptr);
}

void put_u(std::string& out, std::uint64_t v) {
    char b[kUintMax];
    out.append(b, put_uint(b, v));
}

void put_color(std::string& out, Color c, std::string_view indent) {
    out += indent;
    out += "<Color xsi:type=\"RGBAColorType\" red=\"";
    put_float(out, unit_of(c.r));
    out += "\" green=\"";
    put_float(out, unit_of(c.g));
    out += "\" blue=\"";
    put_float(out, unit_of(c.b));
    out += "\" alpha=\"";
    put_float(out, unit_of(c.a));
    out += "\"/>\n";
}

// "x y z,x y z,..."
void put_points(std::string& out, const std::vector<float>& xyz) {
    for (std::size_t i = 0; i + 2 < xyz.size(); i += 3) {
        if (i) out += ',';
        put_float(out, xyz[i]);
        out += ' ';
        put_float(out, xyz[i + 1]);
        out += ' ';
        put_float(out, xyz[i + 2]);
    }
}

// --- plan -------------------------------------------------------------------------------------------------------------

struct Item {
    bool rep = false;            // an InstanceRep of reps[target], else an Instance3D of refs[target]
    std::uint32_t target = 0;
    std::uint32_t node = 0;      // the scene node of an Instance3D (its name and transform)
};
struct Ref {
    std::uint32_t node;
    std::vector<Item> items;
};
struct Rep {
    std::uint32_t node;
    std::vector<std::uint32_t> meshes;  // written meshes, in node order
    std::string file;
};

struct Planner {
    const Scene& s;
    const std::vector<char>& written;       // by mesh
    const std::vector<Matrix4>& transform;  // effective (node-matrix applied)
    std::vector<Ref> refs;
    std::vector<Rep> reps;
    std::map<std::uint32_t, std::uint32_t> ref_memo, wrap_memo, rep_memo;
    std::vector<std::uint32_t> occurrences;  // instance occurrences by node
    std::vector<std::uint8_t> roles;         // 1 reference, 2 representation, 4 instance
    bool reference_nodes = false;

    bool geometry(std::uint32_t x) const {
        const Node& n = s.nodes[x];
        if (!n.polylines.empty()) return true;
        for (std::uint32_t m : n.meshes)
            if (written[m]) return true;
        return false;
    }
    static void deep(int depth) {
        if (depth > kMaxDepth) fail(EncodeErrorCode::InvalidScene, "node tree deeper than 512 (cycle?)");
    }

    std::uint32_t rep(std::uint32_t x) {
        if (auto it = rep_memo.find(x); it != rep_memo.end()) return it->second;
        Rep r{x, {}, {}};
        for (std::uint32_t m : s.nodes[x].meshes)
            if (written[m]) r.meshes.push_back(m);
        reps.push_back(std::move(r));
        return rep_memo[x] = std::uint32_t(reps.size() - 1);
    }

    std::uint32_t reference(std::uint32_t y, int depth) {
        deep(depth);
        if (auto it = ref_memo.find(y); it != ref_memo.end()) return it->second;
        const auto i = std::uint32_t(refs.size());
        refs.push_back({y, {}});
        ref_memo[y] = i;
        if (transform[y] == kIdentity && !geometry(y)) {
            roles[y] |= 1;  // a reference wrapping its own node (below) stands for it in that node's other position
            for (std::uint32_t c : s.nodes[y].children) {
                const Item it = child(c, depth + 1);
                refs[i].items.push_back(it);
            }
        } else {
            reference_nodes = true;
            const Item it = child(y, depth + 1);
            refs[i].items.push_back(it);
        }
        return i;
    }

    std::uint32_t wrap(std::uint32_t x, int depth) {
        deep(depth);
        if (auto it = wrap_memo.find(x); it != wrap_memo.end()) return it->second;
        reference_nodes = true;
        const auto i = std::uint32_t(refs.size());
        refs.push_back({x, {}});
        wrap_memo[x] = i;
        if (geometry(x)) {
            const std::uint32_t r = rep(x);
            refs[i].items.push_back({true, r, x});
        }
        for (std::uint32_t c : s.nodes[x].children) {
            const Item it = child(c, depth + 1);
            refs[i].items.push_back(it);
        }
        return i;
    }

    Item child(std::uint32_t c, int depth) {
        deep(depth);
        const Node& n = s.nodes[c];
        if (n.children.empty() && transform[c] == kIdentity) {
            roles[c] |= 2;
            return {true, rep(c), c};
        }
        roles[c] |= 4;
        ++occurrences[c];
        const std::uint32_t target = !geometry(c) && n.children.size() == 1 ? reference(n.children[0], depth + 1) : wrap(c, depth + 1);
        return {false, target, c};
    }

    bool shared() const {
        for (std::size_t x = 0; x < roles.size(); ++x) {
            const int k = (roles[x] & 1) + ((roles[x] >> 1) & 1) + ((roles[x] >> 2) & 1);
            if (k > 1 || occurrences[x] > 1) return true;
        }
        return false;
    }
};

// --- representation files ---------------------------------------------------------------------------------------------

// Polylines of one colour, in node order.
struct LineRun {
    Color color;
    std::vector<std::uint32_t> lines;
};

std::string rep_xml(const Scene& s, const Rep& r, const std::vector<std::vector<Run>>& runs) {
    std::string out;
    out += "<?xml version=\"1.0\" encoding=\"utf-8\" ?>\n<XMLRepresentation version=\"1.2\"";
    out += kNamespaces;
    out += " xsi:schemaLocation=\"http://www.3ds.com/xsd/3DXML\">\n\t<Root xsi:type=\"BagRepType\" id=\"1\">\n";
    std::uint64_t id = 2;
    for (std::uint32_t mi : r.meshes) {
        const Mesh& m = s.meshes[mi];
        out += "\t\t<Rep xsi:type=\"PolygonalRepType\" id=\"";
        put_u(out, id++);
        out += "\">\n";
        if (!(m.color == kDefaultColor)) {
            out += "\t\t\t<SurfaceAttributes>\n";
            put_color(out, m.color, "\t\t\t\t");
            out += "\t\t\t</SurfaceAttributes>\n";
        }
        out += "\t\t\t<Faces>\n";
        for (const Run& run : runs[mi]) {
            out += "\t\t\t\t<Face triangles=\"";
            for (std::size_t k = std::size_t(run.first) * 3; k < (std::size_t(run.first) + run.count) * 3; ++k) {
                if (k != std::size_t(run.first) * 3) out += ' ';
                put_u(out, m.indices[k]);
            }
            out += "\">\n\t\t\t\t\t<SurfaceAttributes>\n";
            put_color(out, run.color, "\t\t\t\t\t\t");
            out += "\t\t\t\t\t</SurfaceAttributes>\n\t\t\t\t</Face>\n";
        }
        out += "\t\t\t</Faces>\n\t\t\t<VertexBuffer>\n\t\t\t\t<Positions>";
        put_points(out, m.positions);
        out += "</Positions>\n";
        if (!m.normals.empty()) {
            out += "\t\t\t\t<Normals>";
            put_points(out, m.normals);
            out += "</Normals>\n";
        }
        out += "\t\t\t</VertexBuffer>\n\t\t</Rep>\n";
    }
    std::vector<LineRun> lines;
    for (std::uint32_t li : s.nodes[r.node].polylines) {
        const Color c = s.polylines[li].color;
        if (lines.empty() || !(lines.back().color == c)) lines.push_back({c, {}});
        lines.back().lines.push_back(li);
    }
    for (const LineRun& run : lines) {
        out += "\t\t<Rep xsi:type=\"PolygonalRepType\" id=\"";
        put_u(out, id++);
        out += "\">\n\t\t\t<Edges>\n\t\t\t\t<LineAttributes lineType=\"SOLID\" thickness=\"1\">\n";
        put_color(out, run.color, "\t\t\t\t\t");
        out += "\t\t\t\t</LineAttributes>\n";
        for (std::uint32_t li : run.lines) {
            out += "\t\t\t\t<Polyline vertices=\"";
            put_points(out, s.polylines[li].points);
            out += "\"/>\n";
        }
        out += "\t\t\t</Edges>\n\t\t\t<VertexBuffer>\n\t\t\t\t<Positions></Positions>\n\t\t\t</VertexBuffer>\n\t\t</Rep>\n";
    }
    out += "\t</Root>\n</XMLRepresentation>\n";
    return out;
}

// A written mesh's faces: its colour runs without degenerate triangles, runs left empty dropped.
std::vector<cgr_file::Face> uvr_faces(const Mesh& m, const std::vector<Run>& runs) {
    std::vector<cgr_file::Face> faces;
    for (const Run& r : runs) {
        cgr_file::Face f{{}, r.color};
        f.triangles.reserve(std::size_t(r.count) * 3);
        for (std::size_t k = std::size_t(r.first) * 3; k < (std::size_t(r.first) + r.count) * 3; k += 3) {
            const std::uint32_t a = m.indices[k], b = m.indices[k + 1], c = m.indices[k + 2];
            if (a != b && b != c && a != c) f.triangles.insert(f.triangles.end(), {a, b, c});
        }
        if (!f.triangles.empty()) faces.push_back(std::move(f));
    }
    return faces;
}

// The colour of a written mesh's first face (its first run with a triangle that does not repeat a point).
Color first_face_color(const Mesh& m, const std::vector<Run>& runs) {
    for (const Run& r : runs)
        for (std::size_t k = std::size_t(r.first) * 3; k < (std::size_t(r.first) + r.count) * 3; k += 3)
            if (m.indices[k] != m.indices[k + 1] && m.indices[k + 1] != m.indices[k + 2] && m.indices[k] != m.indices[k + 2]) return r.color;
    return m.color;
}

// A binary representation file (counts non-finite coordinates written as 0 in `non_finite`).
Bytes rep_uvr(const Scene& s, const Rep& r, const std::vector<std::vector<Run>>& runs, std::size_t& non_finite) {
    std::deque<std::vector<float>> zeroed;
    std::vector<cgr_file::Body> bodies;
    for (std::uint32_t mi : r.meshes) {
        const Mesh& m = s.meshes[mi];
        cgr_file::Body b;
        b.faces = uvr_faces(m, runs[mi]);
        b.solid = m.kind == BodyKind::Solid;
        b.positions = finite(m.positions, zeroed, non_finite);
        b.normals = m.normals;
        bodies.push_back(std::move(b));
    }
    std::vector<cgr_file::EdgeRun> edges;
    for (std::uint32_t li : s.nodes[r.node].polylines) {
        const Polyline& l = s.polylines[li];
        if (edges.empty() || !(edges.back().color == l.color)) edges.push_back({l.color, {}});
        edges.back().polylines.push_back(finite(l.points, zeroed, non_finite));
    }
    const cgr_file::Tessellation t = cgr_file::write_tessellation(bodies, edges, 1, formats::catia::Generation::Cfv3);
    return cgr_file::write_rep_store(t.scene_graph);
}

class ThreeDxmlEncoder final : public Encoder {
public:
    const EncoderInfo& info() const override {
        static const EncoderInfo i{"3dxml", "3D XML 4.3 (CATIA V5; XML-tessellated or binary UVR representations)", {"3dxml"}, {"xml", "uvr"}};
        return i;
    }

    EncodeResult encode(const Scene& source, const EncodeOptions& options) const override {
        const VertexNormalScene vertex_normals(source);   // the representations hold normals per vertex
        const Scene& scene = vertex_normals.get();
        const bool uvr = options.variant == "uvr";
        if (!options.variant.empty() && options.variant != "xml" && !uvr) fail(EncodeErrorCode::UnknownVariant, "3dxml has no variant '" + options.variant + "'");
        validate(scene);
        Losses losses;
        Scene empty_root;
        const Scene& s = scene.nodes.empty() ? (empty_root = scene, empty_root.make_flat_root(), empty_root) : scene;
        const std::size_t nn = s.nodes.size();

        // Reachable nodes, meshes and polylines.
        std::vector<char> reach(nn, 0), mesh_used(s.meshes.size(), 0), line_used(s.polylines.size(), 0);
        {
            std::vector<std::pair<std::uint32_t, int>> stack{{0, 0}};
            while (!stack.empty()) {
                const auto [x, d] = stack.back();
                stack.pop_back();
                if (d > kMaxDepth) fail(EncodeErrorCode::InvalidScene, "node tree deeper than 512 (cycle?)");
                if (reach[x]) continue;
                reach[x] = 1;
                for (std::uint32_t m : s.nodes[x].meshes) mesh_used[m] = 1;
                for (std::uint32_t l : s.nodes[x].polylines) line_used[l] = 1;
                for (std::uint32_t c : s.nodes[x].children) stack.push_back({c, d + 1});
            }
        }
        report_unreferenced(losses, std::size_t(std::count(mesh_used.begin(), mesh_used.end(), 0)), scene.nodes.empty() ? 0 : std::size_t(std::count(line_used.begin(), line_used.end(), 0)));
        if (s.unit_to_mm != 1.0) losses.add("units", "coordinates are in units of " + std::to_string(s.unit_to_mm) + " mm; 3D XML has no unit field (millimetres)");
        if (!s.warnings.empty()) losses.add("warnings", std::to_string(s.warnings.size()) + " warnings of the scene are not stored; first: " + s.warnings.front());
        std::size_t props = 0, bad_matrix = 0;
        for (const Node& n : s.nodes) props += !n.properties.empty();
        if (props) losses.add("node-properties", std::to_string(props) + " nodes carry named properties, not stored");

        // Meshes that can be written: triangles with vertices.
        std::vector<char> written(s.meshes.size(), 0);
        std::size_t empty = 0, clouds = 0, bare = 0, kinds = 0, vertex_colored = 0, regrouped = 0, degenerate = 0;
        std::vector<std::vector<Run>> runs(s.meshes.size());
        for (std::uint32_t mi = 0; mi < s.meshes.size(); ++mi) {
            if (!mesh_used[mi]) continue;
            const Mesh& m = s.meshes[mi];
            kinds += m.kind != BodyKind::Unknown;
            if (m.positions.empty()) { ++empty; continue; }
            if (m.topology == Topology::Points) { ++clouds; continue; }
            if (m.indices.empty()) { ++bare; continue; }
            if (uvr) {  // a geometry node is read through its faces: it needs a triangle that does not repeat a point
                std::size_t kept = 0;
                for (std::size_t k = 0; k < m.indices.size(); k += 3) {
                    const std::uint32_t a = m.indices[k], b = m.indices[k + 1], c = m.indices[k + 2];
                    const bool ok = a != b && b != c && a != c;
                    kept += ok;
                    degenerate += !ok;
                }
                if (!kept) { ++bare; continue; }
            }
            written[mi] = 1;
            if (has_vertex_colors(m)) {
                ++vertex_colored;
                bool varying;
                const std::vector<Color> tc = triangle_colors(m, varying);
                for (std::uint32_t t = 0; t < tc.size(); ++t) {
                    if (!runs[mi].empty() && runs[mi].back().color == tc[t]) ++runs[mi].back().count;
                    else runs[mi].push_back({t, 1, tc[t]});
                }
            } else {
                bool exact;
                runs[mi] = colour_runs(m, exact);
                bool same = runs[mi].size() == m.groups.size();
                for (std::size_t k = 0; same && k < runs[mi].size(); ++k)
                    same = runs[mi][k].first == m.groups[k].first && runs[mi][k].count == m.groups[k].count && runs[mi][k].color == m.groups[k].color;
                regrouped += !same;
            }
        }
        if (empty) losses.add("empty-meshes", std::to_string(empty) + " meshes without vertices carry nothing a representation could hold");
        if (clouds) losses.add("point-clouds", std::to_string(clouds) + " point clouds not stored (a polygonal representation is read through its faces)");
        if (bare) losses.add("unreferenced-vertices", std::to_string(bare) + " meshes have vertices but no triangle; not written");
        if (degenerate) losses.add("degenerate-triangles", std::to_string(degenerate) + " triangles repeat a point index; the decoder drops them");
        if (uvr) {
            std::size_t unmarked = 0, named = 0, with_normals = 0, recoloured = 0;
            for (std::uint32_t mi = 0; mi < s.meshes.size(); ++mi) {
                if (!written[mi]) continue;
                const Mesh& m = s.meshes[mi];
                unmarked += m.kind == BodyKind::Unknown;
                named += !m.name.empty();
                with_normals += !m.normals.empty();
                recoloured += !(first_face_color(m, runs[mi]) == m.color);
            }
            if (unmarked) losses.add("body-kind", std::to_string(unmarked) + " meshes are neither solid nor surface; their faces are read back as surface faces");
            if (named) losses.add("mesh-names", std::to_string(named) + " mesh names not stored (the decoder names a mesh after its representation file and node offset)");
            if (with_normals) losses.add("normal-quantization", std::to_string(with_normals) + " meshes have normals; stored as an axis and two components truncated to 1/32767, read back as unit vectors");
            if (recoloured) losses.add("mesh-color", std::to_string(recoloured) + " meshes have a colour other than their first face's; read back as the first face's");
        } else if (kinds) {
            losses.add("body-kind", std::to_string(kinds) + " meshes are marked solid or surface, not stored");
        }
        if (vertex_colored) losses.add("vertex-colors", std::to_string(vertex_colored) + " meshes have vertex colours; a face has one colour, a triangle takes its first corner's");
        if (regrouped) losses.add("groups", std::to_string(regrouped) + " meshes have face groups that are not their colour runs (faces tile the triangles in order)");

        // Effective transforms and names.
        std::vector<Matrix4> transform(nn);
        std::vector<std::string> names(nn);
        bool bad_name = false;
        for (std::uint32_t x = 0; x < nn; ++x) {
            const Matrix4& t = s.nodes[x].transform;
            transform[x] = affine(t) ? t : kIdentity;
            if (reach[x] && !affine(t) && t != kIdentity) ++bad_matrix;
            if (reach[x]) names[x] = xml_chars(s.nodes[x].name, bad_name);
        }
        if (bad_matrix) losses.add("node-matrix", std::to_string(bad_matrix) + " transforms are not finite 3x4 affine matrices; written as the identity");
        if (bad_name) losses.add("name-encoding", "names that are not UTF-8 text of XML 1.0 characters had those bytes replaced by U+FFFD");

        Planner p{s, written, transform, {}, {}, {}, {}, {}, std::vector<std::uint32_t>(nn, 0), std::vector<std::uint8_t>(nn, 0), false};
        const Node& n0 = s.nodes[0];
        const bool root_shaped = transform[0] == kIdentity && !p.geometry(0) && n0.children.size() == 1 && names[0] == names[n0.children[0]];
        const std::uint32_t root = p.reference(root_shaped ? n0.children[0] : 0, 0);
        if (!root_shaped) losses.add("root-node", "the root node is not a reference over one node of its name; it is written as the root reference");
        if (p.reference_nodes) losses.add("reference-nodes", "nodes that are neither a reference, an instance of one reference nor a representation are written as a reference of their name over their geometry and children");
        if (p.shared()) losses.add("shared-nodes", "a node reached by several instances, or as both reference, instance or representation, comes back as one node per instance and position");

        // Representation files, in writing order (the order the decoder meets them): names claimed by meshes first, then
        // the representation's name as a file name (rep_base), made unique as base_2, base_3, ...
        std::vector<std::uint32_t> order(p.reps.size());
        for (std::uint32_t i = 0; i < order.size(); ++i) order[i] = i;
        std::set<std::string> taken;
        std::map<std::string, std::size_t> suffix;  // names given per base so far
        for (std::uint32_t i : order) {
            Rep& r = p.reps[i];
            if (r.meshes.empty() || uvr) continue;  // uvr stores no mesh name: the file follows the representation's name only
            const std::string& n = s.meshes[r.meshes[0]].name;
            bool one = rep_file_name(n);
            for (std::uint32_t m : r.meshes) one &= s.meshes[m].name == n;
            if (one && taken.insert(n).second) r.file = n;
        }
        for (std::uint32_t i : order) {
            Rep& r = p.reps[i];
            if (!r.file.empty()) continue;
            std::string base = rep_base(names[r.node]);
            std::size_t& k = suffix[base];  // the first free of base, base_2, base_3, ...
            std::string name = k ? base + "_" + std::to_string(k + 1) : base;
            while (taken.count(name + ".3DRep")) name = base + "_" + std::to_string(++k + 1);
            ++k;
            r.file = name + ".3DRep";
            taken.insert(r.file);
        }
        std::size_t renamed = 0, uses = 0, lines_written = 0;
        std::set<std::uint32_t> distinct, distinct_lines;
        for (const Rep& r : p.reps) {
            for (std::uint32_t m : r.meshes) {
                renamed += s.meshes[m].name != r.file;
                ++uses;
                distinct.insert(m);
            }
            for (std::uint32_t l : s.nodes[r.node].polylines) ++lines_written, distinct_lines.insert(l);
        }
        if (renamed && !uvr) losses.add("mesh-file-names", std::to_string(renamed) + " meshes are named after their representation file, which differs from their name");
        if (uses > distinct.size() || lines_written > distinct_lines.size())
            losses.add("mesh-instancing", "meshes or polylines used by several representations (or twice in one) are written once per use");

        // Representation files, in parallel.
        std::vector<std::string> rep_text(uvr ? 0 : p.reps.size());
        std::vector<Bytes> rep_bin(uvr ? p.reps.size() : 0);
        std::vector<std::size_t> non_finite(uvr ? p.reps.size() : 0, 0);
        std::size_t points = 0;
        for (const Rep& r : p.reps)
            for (std::uint32_t m : r.meshes) points += s.meshes[m].vertex_count();
        const std::size_t grain = std::max<std::size_t>(1, p.reps.size() / std::max<std::size_t>(1, pieces_for(points, 60, options.threads)));
        parallel_for(p.reps.size(), grain, options.threads, [&](std::size_t b, std::size_t e) {
            for (std::size_t i = b; i < e; ++i) {
                if (uvr) rep_bin[i] = rep_uvr(s, p.reps[i], runs, non_finite[i]);
                else rep_text[i] = rep_xml(s, p.reps[i], runs);
            }
        });
        std::size_t zeroed = 0;
        for (std::size_t n : non_finite) zeroed += n;
        if (zeroed) losses.add("non-finite", std::to_string(zeroed) + " NaN or infinite coordinates written as 0 (the decoder refuses them)");

        // Product structure: depth first from the root reference; ids in writing order.
        std::string ps;
        std::vector<std::uint64_t> ref_id(p.refs.size(), 0), rep_id(p.reps.size(), 0);
        std::uint64_t next = 1;
        auto put_name = [&](std::string& out, std::uint32_t node) { put_xml_attr(out, names[node]); };
        auto write_ref = [&](auto&& self, std::uint32_t ri) -> void {
            const std::uint64_t id = ref_id[ri] = next++;
            ps += "\t\t<Reference3D xsi:type=\"Reference3DType\" id=\"";
            put_u(ps, id);
            ps += "\" name=\"";
            put_name(ps, p.refs[ri].node);
            ps += "\">\n\t\t\t<PLM_ExternalID>";
            put_name(ps, p.refs[ri].node);
            ps += "</PLM_ExternalID>\n\t\t</Reference3D>\n";
            for (const Item& it : p.refs[ri].items) {
                if (it.rep) {
                    const Rep& r = p.reps[it.target];
                    if (!rep_id[it.target]) {
                        rep_id[it.target] = next++;
                        ps += "\t\t<ReferenceRep xsi:type=\"ReferenceRepType\" id=\"";
                        put_u(ps, rep_id[it.target]);
                        ps += "\" name=\"";
                        put_name(ps, r.node);
                        ps += uvr ? "\" format=\"UVR\" version=\"1.0\" associatedFile=\"urn:3DXML:" : "\" format=\"TESSELLATED\" version=\"1.2\" associatedFile=\"urn:3DXML:";
                        put_xml_attr(ps, r.file);
                        ps += "\">\n\t\t\t<PLM_ExternalID>";
                        put_name(ps, r.node);
                        ps += "</PLM_ExternalID>\n\t\t\t<V_discipline>Design</V_discipline>\n\t\t\t<V_usage>3DShape</V_usage>\n\t\t\t<V_nature>1</V_nature>\n\t\t</ReferenceRep>\n";
                    }
                    ps += "\t\t<InstanceRep xsi:type=\"InstanceRepType\" id=\"";
                    put_u(ps, next++);
                    ps += "\" name=\"";
                    put_name(ps, r.node);
                    ps += "\">\n\t\t\t<IsAggregatedBy>";
                    put_u(ps, id);
                    ps += "</IsAggregatedBy>\n\t\t\t<IsInstanceOf>";
                    put_u(ps, rep_id[it.target]);
                    ps += "</IsInstanceOf>\n\t\t</InstanceRep>\n";
                    continue;
                }
                const std::uint64_t iid = next++;
                const bool fresh = ref_id[it.target] == 0;
                const std::uint64_t target = fresh ? next : ref_id[it.target];  // a new reference is written right after, with the next id
                ps += "\t\t<Instance3D xsi:type=\"Instance3DType\" id=\"";
                put_u(ps, iid);
                ps += "\" name=\"";
                put_name(ps, it.node);
                ps += "\">\n\t\t\t<IsAggregatedBy>";
                put_u(ps, id);
                ps += "</IsAggregatedBy>\n\t\t\t<IsInstanceOf>";
                put_u(ps, target);
                ps += "</IsInstanceOf>\n\t\t\t<RelativeMatrix>";
                static constexpr int kOrder[12] = {0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14};
                for (int k = 0; k < 12; ++k) {
                    if (k) ps += ' ';
                    put_double(ps, transform[it.node][std::size_t(kOrder[k])]);
                }
                ps += "</RelativeMatrix>\n\t\t</Instance3D>\n";
                if (fresh) self(self, it.target);
            }
        };
        write_ref(write_ref, root);

        std::string doc;
        doc += "<?xml version=\"1.0\" encoding=\"utf-8\" ?>\n<Model_3dxml";
        doc += kNamespaces;
        doc += ">\n\t<Header>\n\t\t<SchemaVersion>4.3</SchemaVersion>\n\t\t<Title>";
        put_name(doc, p.refs[root].node);
        doc += "</Title>\n\t\t<Generator>cadcore</Generator>\n\t</Header>\n\t<ProductStructure root=\"1\">\n";
        doc += ps;
        doc += "\t</ProductStructure>\n</Model_3dxml>\n";

        const std::string root_file = "ProductStructure.3dxml";
        std::string manifest = "<?xml version=\"1.0\" encoding=\"utf-8\" ?>\n<Manifest xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:noNamespaceSchemaLocation=\"Manifest.xsd\">\n\t<Root>";
        manifest += root_file;
        manifest += "</Root>\n\t<WithAuthoringData>false</WithAuthoringData>\n</Manifest>\n";

        auto view = [](const std::string& t) { return ByteView(reinterpret_cast<const std::uint8_t*>(t.data()), t.size()); };
        std::vector<formats::ZipFile> files;
        for (std::uint32_t i : order)
            files.push_back({p.reps[i].file, uvr ? ByteView(rep_bin[i].data(), rep_bin[i].size()) : view(rep_text[i]), formats::ZipMethod::Smallest});
        files.push_back({"Manifest.xml", view(manifest), formats::ZipMethod::Smallest});
        files.push_back({root_file, view(doc), formats::ZipMethod::Smallest});
        formats::ZipOptions z;
        z.threads = options.threads;
        EncodeResult out;
        out.files.push_back({options.base_name + ".3dxml", formats::write_zip(files, z)});
        out.losses = losses.take();
        return out;
    }
};

}  // namespace

const Encoder& threedxml() {
    static const ThreeDxmlEncoder e;
    return e;
}

}  // namespace cadcore::enc
