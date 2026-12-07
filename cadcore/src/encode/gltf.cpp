// glTF 2.0 / GLB encoder, written from the Khronos glTF 2.0 specification; the decoder is src/formats/gltf.cpp.
//
// Variants: "gltf" (JSON file + one side file <base_name>.bin, the default) and "glb" (one binary container:
// 12-byte header, JSON chunk padded with spaces, BIN chunk padded with zeros, both chunk lengths multiples of 4).
//
// Layout. One buffer. Every accessor has its own buffer view, starting at a multiple of 4 (the buffer view and the
// accessor offset must be multiples of the component size, and attribute elements of a view are 4-byte multiples):
//   POSITION  VEC3 float32, min/max of all its vertices (required by the spec)
//   NORMAL    VEC3 float32
//   COLOR_0   VEC4 unsigned byte, normalized (the unorm8 form the spec allows; c / 255 reads back as c)
//   indices   SCALAR unsigned byte / short / int, the smallest type whose maximum value is above every index (the maximum
//             of a type is reserved for primitive restart), the same for the whole mesh; one view per mesh, one accessor
//             per colour run (byteOffset = first corner * component size)
// Floats are written as their exact bits (host byte order is little-endian, like the decoders assume). JSON numbers are
// the shortest text that reads back as the same value (std::to_chars).
//
// Scene mapping (what src/formats/gltf.cpp reads back):
//   - Scene::nodes[0] is the implicit root of the decoder; its children are the nodes of the glTF scene. A node holds one glTF
//     mesh whose primitives are the node's meshes and polylines (a glTF node has at most one mesh). Nodes with the same lists
//     share a glTF mesh.
//   - A triangle mesh is one primitive per colour run (groups as stored, gaps in Mesh::color), all on the same accessors, which
//     the decoder joins into one mesh with groups. The colour of a run is the material's baseColorFactor, c / 255 per channel:
//     the spec defines the factor as a linear multiplier, the decoder reads it back as (v * 255 + 0.5) truncated.
//   - A point cloud is a POINTS primitive, a polyline a LINE_STRIP primitive (>= 2 vertices) with its colour as material.
//   - Node transforms are "matrix" (column-major, written only when not the identity). The spec requires a matrix to be
//     decomposable into translation, rotation and scale (last row 0 0 0 1, no zero column, no shear).
// Not storable, returned as losses: see the `Losses::add` calls; each key is a rule of the format:
//   units              glTF units are metres, there is no unit field (the decoder keeps coordinates as they are)
//   node-properties    named node properties (the decoder reads no extras)
//   body-kind, warnings
//   root-node          a glTF scene has no root node of its own: the root's name, its transform (applied to its children) and
//                      its geometry (put on an extra last child node)
//   node-matrix        a matrix the spec forbids (shear, perspective, zero scale, non-finite), written as the identity
//   mesh-name-sharing  the meshes of one node share the name of their glTF mesh (the first one's)
//   name-encoding      names that are not UTF-8 (JSON is UTF-8) get U+FFFD for each bad byte
//   polylines          fewer than 2 points (a line strip needs 2 vertices)
//   empty-meshes       a primitive has at least one vertex
//   topology           a triangle mesh without triangles is written as points
//   groups             colour runs of the decoder's form: overlapping or empty groups, a mesh colour that differs from the first run
//   unreferenced-meshes / unreferenced-polylines   a glTF mesh is instantiated by nodes only
//   mesh-instancing    a mesh that nodes use together with different other meshes: the file shares its data, a reader reads one copy per combination
//   shared-nodes       a node under several parents (a glTF node has one parent): one copy per parent
//   non-finite         NaN and infinite coordinates and normals (the spec forbids them in attribute data) are written as 0
#include <cmath>
#include <map>
#include <unordered_map>

#include "cadcore/traverse.hpp"
#include "core/parallel.hpp"
#include "encode/common.hpp"
#include "encode/encoders.hpp"

namespace cadcore::enc {
namespace {

constexpr std::uint32_t kGlbMagic = 0x46546C67, kJsonChunk = 0x4E4F534A, kBinChunk = 0x004E4942;
constexpr int kFloat = 5126, kUByte = 5121, kUShort = 5123, kUInt = 5125;
constexpr int kArrayBuffer = 34962, kElementArrayBuffer = 34963;
constexpr int kPoints = 0, kLineStrip = 3, kTriangles = 4;

std::size_t pad4(std::size_t n) { return (n + 3) & ~std::size_t(3); }

// A matrix glTF accepts as "matrix" (see the header).
bool decomposable(const Matrix4& m) {
    for (double v : m)
        if (!std::isfinite(v)) return false;
    if (m[3] != 0 || m[7] != 0 || m[11] != 0 || m[15] != 1) return false;
    double c[3][3];
    for (int i = 0; i < 3; ++i) {
        const double len = std::sqrt(m[i * 4] * m[i * 4] + m[i * 4 + 1] * m[i * 4 + 1] + m[i * 4 + 2] * m[i * 4 + 2]);
        if (len == 0) return false;
        for (int k = 0; k < 3; ++k) c[i][k] = m[i * 4 + k] / len;
    }
    const double det = c[0][0] * (c[1][1] * c[2][2] - c[2][1] * c[1][2]) - c[1][0] * (c[0][1] * c[2][2] - c[2][1] * c[0][2]) +
                       c[2][0] * (c[0][1] * c[1][2] - c[1][1] * c[0][2]);
    return std::fabs(std::fabs(det) - 1.0) < 1e-5;
}

bool is_identity(const Matrix4& m) { return m == kIdentity; }

// --- text ---------------------------------------------------------------------------------------------

// JSON string; bytes that are not UTF-8 become U+FFFD. Returns whether any did.
bool put_string(std::string& out, const std::string& s) {
    bool bad = false;
    out += '"';
    for (std::size_t i = 0; i < s.size();) {
        const unsigned char c = static_cast<unsigned char>(s[i]);
        if (c < 0x80) {
            if (c == '"' || c == '\\') { out += '\\'; out += char(c); }
            else if (c < 0x20) {
                static const char* hex = "0123456789abcdef";
                out += "\\u00";
                out += hex[c >> 4];
                out += hex[c & 15];
            } else out += char(c);
            ++i;
            continue;
        }
        const std::size_t n = c >= 0xF0 && c <= 0xF4 ? 4 : c >= 0xE0 ? 3 : c >= 0xC2 && c < 0xE0 ? 2 : 0;
        bool ok = n != 0 && c < 0xF5 && i + n <= s.size();
        for (std::size_t k = 1; ok && k < n; ++k) ok = (static_cast<unsigned char>(s[i + k]) & 0xC0) == 0x80;
        if (ok && n == 3) {
            const unsigned cp = (c & 15u) << 12 | (static_cast<unsigned char>(s[i + 1]) & 63u) << 6 | (static_cast<unsigned char>(s[i + 2]) & 63u);
            ok = cp >= 0x800 && (cp < 0xD800 || cp > 0xDFFF);
        }
        if (ok && n == 4) {
            const unsigned cp = (c & 7u) << 18 | (static_cast<unsigned char>(s[i + 1]) & 63u) << 12 | (static_cast<unsigned char>(s[i + 2]) & 63u) << 6 |
                                (static_cast<unsigned char>(s[i + 3]) & 63u);
            ok = cp >= 0x10000 && cp <= 0x10FFFF;
        }
        if (ok) { out.append(s, i, n); i += n; }
        else { out += "\xEF\xBF\xBD"; bad = true; ++i; }
    }
    out += '"';
    return bad;
}

void put_u(std::string& out, std::uint64_t v) {
    char b[kUintMax];
    out.append(b, put_uint(b, v));
}
void put_f(std::string& out, float v) {
    char b[kFloatMax];
    out.append(b, put_float(b, v));
}
void put_d(std::string& out, double v) {
    char b[40];
    out.append(b, std::to_chars(b, b + sizeof b, v).ptr);
}

// URI of a side file: every byte that is not unreserved is percent-encoded.
std::string uri_of(const std::string& path) {
    static const char* hex = "0123456789ABCDEF";
    std::string out;
    for (unsigned char c : path) {
        if ((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-' || c == '.' || c == '_' || c == '~') out += char(c);
        else { out += '%'; out += hex[c >> 4]; out += hex[c & 15]; }
    }
    return out;
}

// --- plan ---------------------------------------------------------------------------------------------

// One glTF node as written.
struct OutNode {
    std::string name;
    Matrix4 transform = kIdentity;
    std::vector<std::uint32_t> meshes, polylines;   // sources, already without what cannot be stored
    std::vector<std::uint32_t> children;
    int gltf_mesh = -1;
};

// Colour of a triangle range and the form the decoder gives a mesh's runs back in.
struct MeshPlan {
    bool points = false;                 // written as POINTS (a point cloud, or a triangle mesh without triangles)
    std::vector<Run> runs;               // triangle meshes
    int index_type = kUInt;
    std::size_t index_size = 4;
    // buffer layout
    std::size_t pos_view = 0, nrm_view = 0, col_view = 0, idx_view = 0;
    int pos_acc = -1, nrm_acc = -1, col_acc = -1;
    std::vector<int> run_acc;
    float min[3] = {0, 0, 0}, max[3] = {0, 0, 0};
    std::vector<float> positions, normals;   // copies with the non-finite values zeroed, only for a mesh that has some
    std::size_t non_finite = 0;
    const float* pos_data = nullptr;
    const float* nrm_data = nullptr;
};

struct LinePlan {
    std::size_t view = 0;
    int acc = -1;
    float min[3] = {0, 0, 0}, max[3] = {0, 0, 0};
    std::vector<float> points;
    std::size_t non_finite = 0;
    const float* data = nullptr;
};

struct Accessor {
    std::size_t view;
    std::size_t offset;
    int type;       // component type
    std::size_t count;
    int dims;       // 1, 3 or 4
    bool normalized;
    const float* min = nullptr;
    const float* max = nullptr;
};
struct View {
    std::size_t offset, length;
    int target;
};

// Min and max per axis of `p`; `copy` receives the array with every non-finite value set to 0 when there is one (the spec
// forbids them in attribute data); returns their count. `data` points at the array to write.
std::size_t finite_bounds(const std::vector<float>& p, float* mn, float* mx, std::vector<float>& copy, const float*& data) {
    std::size_t bad = 0;
    for (float f : p) bad += !std::isfinite(f);
    data = p.data();
    if (bad) {
        copy = p;
        for (float& f : copy)
            if (!std::isfinite(f)) f = 0.0f;
        data = copy.data();
    }
    const std::size_t n = p.size() / 3;
    for (int k = 0; k < 3; ++k) mn[k] = mx[k] = n ? data[k] : 0.0f;
    for (std::size_t i = 0; i < n; ++i)
        for (int k = 0; k < 3; ++k) {
            const float v = data[i * 3 + std::size_t(k)];
            if (v < mn[k]) mn[k] = v;
            if (v > mx[k]) mx[k] = v;
        }
    return bad;
}

// Zeroes the non-finite values of a normals array likewise.
std::size_t finite_values(const std::vector<float>& p, std::vector<float>& copy, const float*& data) {
    std::size_t bad = 0;
    for (float f : p) bad += !std::isfinite(f);
    data = p.data();
    if (bad) {
        copy = p;
        for (float& f : copy)
            if (!std::isfinite(f)) f = 0.0f;
        data = copy.data();
    }
    return bad;
}

// The mesh colours as the decoder gives them back: the first run's colour as Mesh::color, groups only from two runs on.
bool decoder_form_differs(const Mesh& m, const std::vector<Run>& runs) {
    if (runs.size() == 1) return !m.groups.empty() || !(runs[0].color == m.color);
    if (!(runs[0].color == m.color)) return true;
    if (runs.size() != m.groups.size()) return true;
    for (std::size_t i = 0; i < runs.size(); ++i)
        if (runs[i].first != m.groups[i].first || runs[i].count != m.groups[i].count || !(runs[i].color == m.groups[i].color)) return true;
    return false;
}

class GltfEncoder final : public Encoder {
public:
    const EncoderInfo& info() const override {
        static const EncoderInfo i{"gltf", "glTF 2.0 (JSON + .bin) and GLB", {"gltf", "glb"}, {"gltf", "glb"}};
        return i;
    }

    EncodeResult encode(const Scene& scene, const EncodeOptions& options) const override {
        bool glb;
        if (options.variant.empty() || options.variant == "gltf") glb = false;
        else if (options.variant == "glb") glb = true;
        else fail(EncodeErrorCode::UnknownVariant, "gltf has no variant '" + options.variant + "'");
        validate(scene);

        Losses losses;
        std::vector<OutNode> nodes;
        std::vector<std::uint32_t> roots;
        build_tree(scene, nodes, roots, losses);

        // glTF meshes: one per distinct (meshes, polylines) list of a node
        std::vector<std::pair<std::vector<std::uint32_t>, std::vector<std::uint32_t>>> gmeshes;
        {
            std::map<std::pair<std::vector<std::uint32_t>, std::vector<std::uint32_t>>, int> seen;
            for (OutNode& n : nodes) {
                if (n.meshes.empty() && n.polylines.empty()) continue;
                auto key = std::make_pair(n.meshes, n.polylines);
                auto it = seen.find(key);
                if (it == seen.end()) {
                    it = seen.emplace(key, int(gmeshes.size())).first;
                    gmeshes.push_back(key);
                }
                n.gltf_mesh = it->second;
            }
        }

        // a mesh used by nodes with different lists is a primitive of several glTF meshes, which a reader reads as several meshes
        {
            std::map<std::uint32_t, std::size_t> mesh_uses, line_uses;
            for (const auto& g : gmeshes) {
                for (std::uint32_t mi : g.first) ++mesh_uses[mi];
                for (std::uint32_t li : g.second) ++line_uses[li];
            }
            std::size_t copies = 0;
            for (const auto& [mi, n] : mesh_uses) copies += n - 1;
            for (const auto& [li, n] : line_uses) copies += n - 1;
            if (copies) losses.add("mesh-instancing", std::to_string(copies) + " meshes and polylines used with different companions by several nodes are read back as one copy per combination (the data is written once)");
        }

        // geometry actually written
        std::map<std::uint32_t, MeshPlan> mplans;
        std::map<std::uint32_t, LinePlan> lplans;
        for (const auto& g : gmeshes) {
            for (std::uint32_t mi : g.first) mplans.try_emplace(mi);
            for (std::uint32_t li : g.second) lplans.try_emplace(li);
        }
        std::size_t topology = 0, group_changed = 0;
        for (auto& [mi, p] : mplans) {
            const Mesh& m = scene.meshes[mi];
            p.points = m.topology == Topology::Points || m.indices.empty();
            if (m.topology == Topology::Triangles && m.indices.empty()) ++topology;
            if (p.points) {
                group_changed += !m.groups.empty();
                continue;
            }
            bool exact;
            p.runs = colour_runs(m, exact);
            if (!exact || decoder_form_differs(m, p.runs)) ++group_changed;
            const std::size_t nv = m.vertex_count();
            if (nv > 0xFFFFFFFEull) fail(EncodeErrorCode::Unsupported, "more than 2^32 - 2 vertices in one mesh");
            p.index_type = nv <= 255 ? kUByte : nv <= 65535 ? kUShort : kUInt;
            p.index_size = p.index_type == kUByte ? 1 : p.index_type == kUShort ? 2 : 4;
        }
        if (topology) losses.add("topology", std::to_string(topology) + " triangle meshes without triangles are written as points");
        if (group_changed) losses.add("groups", std::to_string(group_changed) + " meshes have face groups the decoder gives back in another form (overlapping or empty groups, first run colour as mesh colour)");

        // names shared by the meshes of a node
        std::size_t renamed = 0, bad_utf8 = 0;
        for (const auto& g : gmeshes) {
            for (std::uint32_t mi : g.first)
                if (scene.meshes[mi].name != scene.meshes[g.first.front()].name) { ++renamed; break; }
        }
        if (renamed) losses.add("mesh-name-sharing", std::to_string(renamed) + " glTF meshes hold meshes of different names; they share the first one's");

        // ---- layout: views and accessors
        std::vector<View> views;
        std::vector<Accessor> accessors;
        std::size_t total = 0;
        auto add_view = [&](std::size_t length, int target) {
            views.push_back({total, length, target});
            total += pad4(length);
            return views.size() - 1;
        };
        auto add_acc = [&](Accessor a) { accessors.push_back(a); return int(accessors.size() - 1); };
        for (auto& [mi, p] : mplans) {
            const Mesh& m = scene.meshes[mi];
            const std::size_t nv = m.vertex_count();
            p.pos_view = add_view(nv * 12, kArrayBuffer);
            if (!m.normals.empty()) p.nrm_view = add_view(nv * 12, kArrayBuffer);
            if (!m.colors.empty()) p.col_view = add_view(nv * 4, kArrayBuffer);
            if (!p.points) p.idx_view = add_view(m.indices.size() * p.index_size, kElementArrayBuffer);
        }
        for (auto& [li, p] : lplans) p.view = add_view(scene.polylines[li].points.size() / 3 * 12, kArrayBuffer);

        // min/max and finiteness, in parallel
        {
            std::vector<std::function<void()>> tasks;
            for (auto& [mi, p] : mplans) {
                tasks.push_back([&, mi = mi] {
                    MeshPlan& q = mplans.at(mi);
                    const Mesh& m = scene.meshes[mi];
                    q.non_finite = finite_bounds(m.positions, q.min, q.max, q.positions, q.pos_data);
                    q.non_finite += finite_values(m.normals, q.normals, q.nrm_data);
                });
            }
            for (auto& [li, p] : lplans)
                tasks.push_back([&, li = li] {
                    LinePlan& q = lplans.at(li);
                    q.non_finite = finite_bounds(scene.polylines[li].points, q.min, q.max, q.points, q.data);
                });
            run_all(tasks, options.threads);
        }
        std::size_t non_finite = 0;
        for (auto& [mi, p] : mplans) non_finite += p.non_finite;
        for (auto& [li, p] : lplans) non_finite += p.non_finite;
        if (non_finite) losses.add("non-finite", std::to_string(non_finite) + " NaN or infinite coordinates and normals written as 0 (glTF attribute data must be finite)");

        for (auto& [mi, p] : mplans) {
            const Mesh& m = scene.meshes[mi];
            const std::size_t nv = m.vertex_count();
            Accessor a{p.pos_view, 0, kFloat, nv, 3, false, p.min, p.max};
            p.pos_acc = add_acc(a);
            if (!m.normals.empty()) p.nrm_acc = add_acc({p.nrm_view, 0, kFloat, nv, 3, false});
            if (!m.colors.empty()) p.col_acc = add_acc({p.col_view, 0, kUByte, nv, 4, true});
            if (!p.points)
                for (const Run& r : p.runs) p.run_acc.push_back(add_acc({p.idx_view, std::size_t(r.first) * 3 * p.index_size, p.index_type, std::size_t(r.count) * 3, 1, false}));
        }
        for (auto& [li, p] : lplans) p.acc = add_acc({p.view, 0, kFloat, scene.polylines[li].points.size() / 3, 3, false, p.min, p.max});

        // ---- binary data
        std::vector<std::uint8_t> bin(total);
        {
            std::vector<std::function<void()>> tasks;
            for (auto& [mi, p] : mplans)
                tasks.push_back([&, mi = mi] {
                    const MeshPlan& q = mplans.at(mi);
                    const Mesh& m = scene.meshes[mi];
                    auto put = [&](std::size_t view, const void* src, std::size_t n) { if (n) std::memcpy(bin.data() + views[view].offset, src, n); };
                    put(q.pos_view, q.pos_data, m.positions.size() * 4);
                    if (!m.normals.empty()) put(q.nrm_view, q.nrm_data, m.normals.size() * 4);
                    if (!m.colors.empty()) put(q.col_view, m.colors.data(), m.colors.size());
                    if (q.points) return;
                    std::uint8_t* d = bin.data() + views[q.idx_view].offset;
                    if (q.index_size == 4) std::memcpy(d, m.indices.data(), m.indices.size() * 4);
                    else if (q.index_size == 2)
                        for (std::size_t i = 0; i < m.indices.size(); ++i) { const auto v = std::uint16_t(m.indices[i]); std::memcpy(d + i * 2, &v, 2); }
                    else
                        for (std::size_t i = 0; i < m.indices.size(); ++i) d[i] = std::uint8_t(m.indices[i]);
                });
            for (auto& [li, p] : lplans)
                tasks.push_back([&, li = li] {
                    const Polyline& l = scene.polylines[li];
                    std::memcpy(bin.data() + views[lplans.at(li).view].offset, lplans.at(li).data, l.points.size() * 4);
                });
            // tasks per mesh: a mesh is one memory-bound copy, so one task each is enough
            run_all(tasks, options.threads);
        }

        // ---- materials
        std::vector<Color> materials;
        std::unordered_map<std::uint32_t, int> material_of;
        auto material = [&](Color c) {
            const std::uint32_t k = std::uint32_t(c.r) << 24 | std::uint32_t(c.g) << 16 | std::uint32_t(c.b) << 8 | c.a;
            auto it = material_of.find(k);
            if (it == material_of.end()) {
                it = material_of.emplace(k, int(materials.size())).first;
                materials.push_back(c);
            }
            return it->second;
        };

        // ---- JSON
        std::string j;
        j.reserve(4096 + nodes.size() * 80 + accessors.size() * 120);
        j += "{\"asset\":{\"version\":\"2.0\",\"generator\":\"cadcore\"}";
        const std::string bin_path = options.base_name + ".bin";
        if (total) {
            j += ",\"buffers\":[{\"byteLength\":";
            put_u(j, total);
            if (!glb) { j += ",\"uri\":"; put_string(j, uri_of(bin_path)); }
            j += "}]";
        }
        if (!views.empty()) {
            j += ",\"bufferViews\":[";
            for (std::size_t i = 0; i < views.size(); ++i) {
                if (i) j += ',';
                j += "{\"buffer\":0,\"byteOffset\":";
                put_u(j, views[i].offset);
                j += ",\"byteLength\":";
                put_u(j, views[i].length);
                j += ",\"target\":";
                put_u(j, std::uint64_t(views[i].target));
                j += '}';
            }
            j += ']';
        }
        if (!accessors.empty()) {
            j += ",\"accessors\":[";
            for (std::size_t i = 0; i < accessors.size(); ++i) {
                const Accessor& a = accessors[i];
                if (i) j += ',';
                j += "{\"bufferView\":";
                put_u(j, a.view);
                if (a.offset) { j += ",\"byteOffset\":"; put_u(j, a.offset); }
                j += ",\"componentType\":";
                put_u(j, std::uint64_t(a.type));
                if (a.normalized) j += ",\"normalized\":true";
                j += ",\"count\":";
                put_u(j, a.count);
                j += a.dims == 1 ? ",\"type\":\"SCALAR\"" : a.dims == 3 ? ",\"type\":\"VEC3\"" : ",\"type\":\"VEC4\"";
                if (a.min) {
                    for (int pass = 0; pass < 2; ++pass) {
                        j += pass ? ",\"max\":[" : ",\"min\":[";
                        const float* v = pass ? a.max : a.min;
                        for (int k = 0; k < 3; ++k) { if (k) j += ','; put_f(j, v[k]); }
                        j += ']';
                    }
                }
                j += '}';
            }
            j += ']';
        }
        std::string meshes_json;
        if (!gmeshes.empty()) {
            meshes_json = ",\"meshes\":[";
            for (std::size_t g = 0; g < gmeshes.size(); ++g) {
                if (g) meshes_json += ',';
                const auto& [ms, ls] = gmeshes[g];
                meshes_json += "{\"name\":";
                bad_utf8 += put_string(meshes_json, ms.empty() ? std::string() : scene.meshes[ms.front()].name);
                meshes_json += ",\"primitives\":[";
                bool first = true;
                auto sep = [&] { if (!first) meshes_json += ','; first = false; };
                for (std::uint32_t mi : ms) {
                    const Mesh& m = scene.meshes[mi];
                    const MeshPlan& p = mplans.at(mi);
                    auto attributes = [&] {
                        meshes_json += "\"attributes\":{\"POSITION\":";
                        put_u(meshes_json, std::uint64_t(p.pos_acc));
                        if (p.nrm_acc >= 0) { meshes_json += ",\"NORMAL\":"; put_u(meshes_json, std::uint64_t(p.nrm_acc)); }
                        if (p.col_acc >= 0) { meshes_json += ",\"COLOR_0\":"; put_u(meshes_json, std::uint64_t(p.col_acc)); }
                        meshes_json += '}';
                    };
                    if (p.points) {
                        sep();
                        meshes_json += '{';
                        attributes();
                        meshes_json += ",\"material\":";
                        put_u(meshes_json, std::uint64_t(material(m.color)));
                        meshes_json += ",\"mode\":0}";
                        continue;
                    }
                    for (std::size_t r = 0; r < p.runs.size(); ++r) {
                        sep();
                        meshes_json += '{';
                        attributes();
                        meshes_json += ",\"indices\":";
                        put_u(meshes_json, std::uint64_t(p.run_acc[r]));
                        meshes_json += ",\"material\":";
                        put_u(meshes_json, std::uint64_t(material(p.runs[r].color)));
                        meshes_json += '}';
                    }
                }
                for (std::uint32_t li : ls) {
                    sep();
                    meshes_json += "{\"attributes\":{\"POSITION\":";
                    put_u(meshes_json, std::uint64_t(lplans.at(li).acc));
                    meshes_json += "},\"material\":";
                    put_u(meshes_json, std::uint64_t(material(scene.polylines[li].color)));
                    meshes_json += ",\"mode\":3}";
                }
                meshes_json += "]}";
            }
            meshes_json += ']';
        }
        if (!materials.empty()) {
            j += ",\"materials\":[";
            for (std::size_t i = 0; i < materials.size(); ++i) {
                const Color c = materials[i];
                if (i) j += ',';
                j += "{\"pbrMetallicRoughness\":{\"baseColorFactor\":[";
                const std::uint8_t ch[4] = {c.r, c.g, c.b, c.a};
                for (int k = 0; k < 4; ++k) { if (k) j += ','; put_f(j, unit_of(ch[k])); }
                j += "],\"metallicFactor\":0},\"doubleSided\":true";
                if (c.a != 255) j += ",\"alphaMode\":\"BLEND\"";
                j += '}';
            }
            j += ']';
        }
        j += meshes_json;
        if (!nodes.empty()) {
            j += ",\"nodes\":[";
            for (std::size_t i = 0; i < nodes.size(); ++i) {
                const OutNode& n = nodes[i];
                if (i) j += ',';
                j += '{';
                bool first = true;
                auto key = [&](const char* k) { if (!first) j += ','; first = false; j += '"'; j += k; j += "\":"; };
                if (!n.name.empty()) { key("name"); bad_utf8 += put_string(j, n.name); }
                if (!n.children.empty()) {
                    key("children");
                    j += '[';
                    for (std::size_t c = 0; c < n.children.size(); ++c) { if (c) j += ','; put_u(j, n.children[c]); }
                    j += ']';
                }
                if (n.gltf_mesh >= 0) { key("mesh"); put_u(j, std::uint64_t(n.gltf_mesh)); }
                if (!is_identity(n.transform)) {
                    key("matrix");
                    j += '[';
                    for (int k = 0; k < 16; ++k) { if (k) j += ','; put_d(j, n.transform[std::size_t(k)]); }
                    j += ']';
                }
                j += '}';
            }
            j += "],\"scene\":0,\"scenes\":[{\"nodes\":[";
            for (std::size_t i = 0; i < roots.size(); ++i) { if (i) j += ','; put_u(j, roots[i]); }
            j += "]}]";
        }
        j += '}';
        if (bad_utf8) losses.add("name-encoding", std::to_string(bad_utf8) + " names that are not UTF-8 had their invalid bytes replaced by U+FFFD");

        EncodeResult r;
        if (glb) {
            const std::size_t jlen = pad4(j.size()), blen = total;
            std::vector<std::uint8_t> out(12 + 8 + jlen + (blen ? 8 + blen : 0));
            std::uint8_t* p = out.data();
            p = LE::u32(p, kGlbMagic);
            p = LE::u32(p, 2);
            p = LE::u32(p, std::uint32_t(out.size()));
            p = LE::u32(p, std::uint32_t(jlen));
            p = LE::u32(p, kJsonChunk);
            std::memcpy(p, j.data(), j.size());
            std::memset(p + j.size(), ' ', jlen - j.size());
            p += jlen;
            if (blen) {
                p = LE::u32(p, std::uint32_t(blen));
                p = LE::u32(p, kBinChunk);
                std::memcpy(p, bin.data(), blen);
            }
            if (out.size() > 0xFFFFFFFFull) fail(EncodeErrorCode::Unsupported, "a GLB file is limited to 4 GiB");
            r.files.push_back({options.base_name + ".glb", std::move(out)});
        } else {
            r.files.push_back({options.base_name + ".gltf", std::vector<std::uint8_t>(j.begin(), j.end())});
            if (total) r.files.push_back({bin_path, std::move(bin)});
        }
        r.losses = losses.take();
        return r;
    }

private:
    // The glTF nodes: the root's children become scene roots (the decoder's root is implicit); what the root itself holds
    // moves to an extra last root node; a node under several parents is copied per parent. Meshes and polylines that cannot be
    // stored are left out of the lists.
    static void build_tree(const Scene& scene, std::vector<OutNode>& nodes, std::vector<std::uint32_t>& roots, Losses& losses) {
        std::vector<char> mesh_used(scene.meshes.size(), 0), line_used(scene.polylines.size(), 0);
        std::size_t empty_meshes = 0, short_lines = 0, bad_matrix = 0, with_properties = 0, copies = 0;
        auto keep_geometry = [&](const Node& src, OutNode& out) {
            for (std::uint32_t mi : src.meshes) {
                mesh_used[mi] = 1;
                if (scene.meshes[mi].positions.empty()) ++empty_meshes;
                else out.meshes.push_back(mi);
            }
            for (std::uint32_t li : src.polylines) {
                line_used[li] = 1;
                if (scene.polylines[li].points.size() < 6) ++short_lines;
                else out.polylines.push_back(li);
            }
        };
        auto matrix = [&](const Matrix4& m) {
            if (decomposable(m)) return m;
            ++bad_matrix;
            return kIdentity;
        };
        Node virtual_root;
        const Node* root;
        if (scene.nodes.empty()) {
            for (std::uint32_t i = 0; i < scene.meshes.size(); ++i) virtual_root.meshes.push_back(i);
            for (std::uint32_t i = 0; i < scene.polylines.size(); ++i) virtual_root.polylines.push_back(i);
            root = &virtual_root;
        } else {
            root = &scene.nodes[0];
        }
        std::vector<char> visited(scene.nodes.size(), 0);
        auto visit = [&](auto&& self, std::uint32_t id, const Matrix4& fold, int depth) -> std::uint32_t {
            if (depth > 512) fail(EncodeErrorCode::InvalidScene, "node tree deeper than 512 (cycle?)");
            const Node& src = scene.nodes[id];
            if (visited[id]) ++copies;
            visited[id] = 1;
            if (!src.properties.empty()) ++with_properties;
            const auto at = std::uint32_t(nodes.size());
            nodes.emplace_back();
            nodes[at].name = src.name;
            nodes[at].transform = matrix(depth == 0 && !is_identity(fold) ? multiply(fold, src.transform) : src.transform);
            keep_geometry(src, nodes[at]);
            for (std::uint32_t c : src.children) {
                const std::uint32_t child = self(self, c, kIdentity, depth + 1);
                nodes[at].children.push_back(child);
            }
            return at;
        };
        const bool has_nodes = !scene.nodes.empty();
        if (has_nodes) {
            visited[0] = 1;
            if (!root->properties.empty()) ++with_properties;
            for (std::uint32_t c : root->children) roots.push_back(visit(visit, c, root->transform, 0));
        }
        const bool geometry = !root->meshes.empty() || !root->polylines.empty();
        OutNode payload;
        payload.name = root->name;
        payload.transform = matrix(root->transform);
        keep_geometry(*root, payload);
        const bool payload_used = geometry;   // an empty node when everything it held cannot be stored
        if (payload_used) {
            roots.push_back(std::uint32_t(nodes.size()));
            nodes.push_back(std::move(payload));
        }
        if (geometry || !is_identity(root->transform) || (!payload_used && root->name != "root" && has_nodes))
            losses.add("root-node", "the root node's " + std::string(geometry ? "geometry is on an extra last node; " : "") +
                                        "name, transform (applied to its children) and geometry have no root node of their own in a glTF scene");
        if (empty_meshes) losses.add("empty-meshes", std::to_string(empty_meshes) + " meshes without vertices not written (a primitive has at least one vertex)");
        if (short_lines) losses.add("polylines", std::to_string(short_lines) + " polylines with fewer than 2 points not written (a line strip needs 2 vertices)");
        if (bad_matrix) losses.add("node-matrix", std::to_string(bad_matrix) + " node matrices are not decomposable into translation, rotation and scale (glTF requires it); written as the identity");
        if (copies) losses.add("shared-nodes", std::to_string(copies) + " nodes under several parents were copied once per parent (a glTF node has one parent)");
        if (with_properties) losses.add("node-properties", std::to_string(with_properties) + " nodes carry named properties, not stored");
        const auto unused = std::count(mesh_used.begin(), mesh_used.end(), 0);
        if (unused) losses.add("unreferenced-meshes", std::to_string(unused) + " meshes are not reachable from the root node and were not written");
        const auto lines_unused = std::count(line_used.begin(), line_used.end(), 0);
        if (lines_unused) losses.add("unreferenced-polylines", std::to_string(lines_unused) + " polylines are not reachable from the root node and were not written");
        if (scene.unit_to_mm != 1.0) losses.add("units", "coordinates are in units of " + std::to_string(scene.unit_to_mm) + " mm; glTF units are metres and the format has no unit field");
        if (!scene.warnings.empty()) losses.add("warnings", std::to_string(scene.warnings.size()) + " warnings of the scene are not stored; first: " + scene.warnings.front());
        std::size_t kinds = 0;
        for (std::size_t i = 0; i < scene.meshes.size(); ++i) kinds += mesh_used[i] && scene.meshes[i].kind != BodyKind::Unknown;
        if (kinds) losses.add("body-kind", std::to_string(kinds) + " meshes are marked solid or surface, not stored");
    }
};

}  // namespace

const Encoder& gltf() {
    static const GltfEncoder e;
    return e;
}

}  // namespace cadcore::enc
