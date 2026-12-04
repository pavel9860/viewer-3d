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
#include <string>
#include <unordered_map>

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

struct Builder {
    Scene& scene;
    const std::vector<float>& pos;      // global positions
    const std::vector<std::uint8_t>& vcol;  // global vertex colours (may be empty)
    const std::vector<char>& vhas;      // global: the v statement carried a colour
    const std::vector<float>& nrm;      // global normals
    std::vector<std::uint32_t> remap;   // global index -> local index + 1 (0 = unmapped) for the current mesh, no normal
    // The first normal a position is used with (one per position on a smooth mesh): its local index + 1; later normals of
    // the same position go through `with_normal` (global index, normal) -> local index + 1
    struct First { std::uint32_t normal = 0, slot = 0; };
    std::vector<First> first;
    std::unordered_map<std::uint64_t, std::uint32_t> with_normal;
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
        m.positions.insert(m.positions.end(), &pos[g * 3], &pos[g * 3] + 3);
        const std::size_t nv = m.vertex_count();
        const bool colored = !vcol.empty() && vhas[g];
        if (colored || !m.colors.empty()) {
            m.colors.resize((nv - 1) * 4, 255);
            if (colored) m.colors.insert(m.colors.end(), &vcol[g * 4], &vcol[g * 4] + 4);
            else m.colors.insert(m.colors.end(), {255, 255, 255, 255});
        }
        if (n || !m.normals.empty()) {
            m.normals.resize((nv - 1) * 3, 0.0f);
            if (n) m.normals.insert(m.normals.end(), &nrm[(n - 1) * 3], &nrm[(n - 1) * 3] + 3);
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
        if (remap.size() < pos.size() / 3) remap.resize(pos.size() / 3, 0), first.resize(pos.size() / 3);
        First& f = first[g];
        const bool is_first = n && f.slot == 0;
        std::uint32_t& slot = !n ? remap[g] : is_first || f.normal == n ? f.slot : with_normal[std::uint64_t(g) << 32 | n];
        if (slot == 0) {
            add_vertex(*mesh, g, n);
            slot = std::uint32_t(mesh->vertex_count());
            if (!n) touched.push_back(g);
            else if (is_first) { f.normal = n; touched_first.push_back(g); }
        }
        return slot - 1;
    }
};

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

    std::vector<float> pos, nrm;
    std::vector<std::uint8_t> vcol;
    std::vector<char> vhas;
    std::unordered_map<std::string, Material> materials;
    Builder b{scene, pos, vcol, vhas, nrm, {}, {}, {}, {}, {}};
    std::vector<std::uint32_t> poly_normals;
    std::ptrdiff_t points_mesh = -1;  // scene.meshes index of the point-cloud mesh of the current object
    std::vector<std::uint32_t> poly;
    std::string pending_name = "default";
    bool have_mesh = false;
    Color line_color{0, 0, 0, 255};  // Polyline::color until a usemtl names a material

    text::Cursor c(src);
    c.set_hash_comments(true);
    while (!c.eof()) {
        std::string_view kw = c.token();
        if (kw.empty()) {
            c.next_line();
            continue;
        }
        if (kw == "v") {
            float xyz[3];
            for (float& v : xyz) v = c.number<float>("vertex");
            pos.insert(pos.end(), xyz, xyz + 3);
            float extra[4];
            int ne = 0;
            while (ne < 4 && c.try_number(extra[ne])) ++ne;
            if (ne >= 3) {  // x y z r g b extension
                if (vcol.empty()) vcol.assign((pos.size() / 3 - 1) * 4, 255);
                for (int k = 0; k < 3; ++k) vcol.push_back(std::uint8_t(extra[k] <= 0 ? 0 : extra[k] >= 1 ? 255 : extra[k] * 255 + 0.5f));
                vcol.push_back(255);
                vhas.push_back(1);
            } else {
                if (!vcol.empty()) vcol.insert(vcol.end(), {255, 255, 255, 255});
                vhas.push_back(0);
            }
        } else if (kw == "vn") {
            float n[3] = {0, 0, 0};
            for (float& v : n)
                if (!c.try_number(v)) break;
            nrm.insert(nrm.end(), n, n + 3);
        } else if (kw == "f" || kw == "l") {
            if (!have_mesh) {
                b.begin(pending_name);
                have_mesh = true;
            }
            poly.clear();
            poly_normals.clear();
            const long long nverts = static_cast<long long>(pos.size() / 3);
            const long long nnormals = static_cast<long long>(nrm.size() / 3);
            while (!c.at_eol()) {
                long long i = c.integer("face index");
                if (i < 0) i += nverts + 1;
                if (i < 1 || i > nverts) fail(ErrorCode::Malformed, "face index " + std::to_string(i) + " out of range", c.offset());
                poly.push_back(std::uint32_t(i - 1));
                long long vn = 0;
                for (int slash = 0; c.peek() == '/'; ++slash) {  // v/vt/vn: the texture part is skipped
                    c.consume('/');
                    long long part;
                    if (c.try_int(part) && slash == 1) vn = part < 0 ? part + nnormals + 1 : part;
                }
                poly_normals.push_back(vn >= 1 && vn <= nnormals ? std::uint32_t(vn) : 0);
            }
            if (kw == "f") {
                if (poly.size() < 3) {
                    scene.warnings.push_back("face with fewer than 3 vertices skipped");
                } else {
                    std::uint32_t a = b.local(poly[0], poly_normals[0]);
                    for (std::size_t k = 1; k + 1 < poly.size(); ++k) {
                        b.mesh->indices.push_back(a);
                        b.mesh->indices.push_back(b.local(poly[k], poly_normals[k]));
                        b.mesh->indices.push_back(b.local(poly[k + 1], poly_normals[k + 1]));
                        b.mesh->groups.back().count++;
                    }
                }
            } else if (poly.size() >= 2) {
                Polyline pl;
                pl.color = line_color;
                for (auto g : poly) pl.points.insert(pl.points.end(), &pos[g * 3], &pos[g * 3] + 3);
                scene.polylines.push_back(std::move(pl));
            }
        } else if (kw == "p") {
            const long long nverts = static_cast<long long>(pos.size() / 3);
            while (!c.at_eol()) {
                long long i = c.integer("point index");
                if (i < 0) i += nverts + 1;
                if (i < 1 || i > nverts) fail(ErrorCode::Malformed, "point index out of range", c.offset());
                if (points_mesh < 0) {  // the first p of this object: a point cloud mesh of its own, in file order
                    scene.meshes.emplace_back();
                    scene.meshes.back().name = pending_name;
                    scene.meshes.back().topology = Topology::Points;
                    points_mesh = std::ptrdiff_t(scene.meshes.size() - 1);
                    if (b.mesh) b.mesh = &scene.meshes[b.cur];  // emplace_back may have moved the meshes
                }
                b.add_vertex(scene.meshes[std::size_t(points_mesh)], std::uint32_t(i - 1), 0);
            }
        } else if (kw == "o" || kw == "g") {
            pending_name = std::string(c.rest_of_line());
            points_mesh = -1;
            if (have_mesh && b.mesh->triangle_count() == 0) {
                b.mesh->name = pending_name;
            } else {
                have_mesh = false;
            }
            continue;
        } else if (kw == "usemtl") {
            auto it = materials.find(std::string(c.rest_of_line()));
            b.group_color = line_color = it != materials.end() ? it->second.color : Color{200, 200, 200, 255};
            if (have_mesh) b.start_group();
            continue;
        } else if (kw == "mtllib") {
            std::string_view file = c.rest_of_line();
            if (!opt.load_resource) {
                scene.warnings.push_back("material library '" + std::string(file) + "' not loaded (no resource loader)");
            } else if (auto bytes = opt.load_resource(file)) {
                parse_mtl({reinterpret_cast<const char*>(bytes->data()), bytes->size()}, materials);
            } else if (auto dot = file.rfind('.'); dot != std::string_view::npos && file.substr(dot) != ".mtl" &&
                       (bytes = opt.load_resource(std::string(file.substr(0, dot)) + ".mtl"))) {
                // Exporters sometimes reference "x.mat" while writing "x.mtl"; assimp applies the same fallback.
                scene.notes.push_back("material library '" + std::string(file) + "' resolved as '" + std::string(file.substr(0, dot)) + ".mtl'");
                parse_mtl({reinterpret_cast<const char*>(bytes->data()), bytes->size()}, materials);
            } else {
                scene.warnings.push_back("material library '" + std::string(file) + "' not found");
            }
            continue;
        }
        c.next_line();
    }
    b.finish_mesh();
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
        if (pos.empty()) {
            scene.notes.push_back("no vertices: an empty scene");
            return scene;
        }
        Mesh pts;
        pts.name = "points";
        pts.topology = Topology::Points;
        pts.positions = pos;
        pts.colors = vcol;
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
