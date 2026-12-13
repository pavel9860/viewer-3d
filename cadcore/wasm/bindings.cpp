// Emscripten bindings: decode bytes into a Scene that stays in WASM memory; JS reads the arrays in place
// (typed-array views over the module heap, no copies). Linked files come through a JS resolver callback.
#include <emscripten/bind.h>
#include <emscripten/val.h>

#include <memory>
#include <string>
#include <type_traits>

#include "cadcore/catia.hpp"
#include "cadcore/decode.hpp"
#include "cadcore/stats.hpp"
#include "cadcore/viewmesh.hpp"

using emscripten::val;
using namespace cadcore;

namespace {

// a JS typed array of T copied into a vector
template <class T> std::vector<T> vec(const val& a) {
    std::vector<T> v(a["length"].as<size_t>());
    val(emscripten::typed_memory_view(v.size(), v.data())).call<void>("set", a);
    return v;
}

template <class T> val view(const std::vector<T>& v) {
    return val(emscripten::typed_memory_view(v.size(), v.data()));
}

// JS-visible handle that owns a decoded Scene. Views are valid until the handle is deleted or memory grows.
class SceneHandle {
public:
    explicit SceneHandle(Scene s) : s_(std::make_shared<Scene>(std::move(s))) {}
    std::string format() const { return s_->format; }
    double unitToMm() const { return s_->unit_to_mm; }
    std::string hash() const {
        char b[20];
        std::snprintf(b, sizeof b, "%016llx", static_cast<unsigned long long>(scene_hash(*s_)));
        return b;
    }
    unsigned meshCount() const { return unsigned(s_->meshes.size()); }
    unsigned polylineCount() const { return unsigned(s_->polylines.size()); }
    unsigned nodeCount() const { return unsigned(s_->nodes.size()); }
    val warnings() const { return strings(s_->warnings); }
    val notes() const { return strings(s_->notes); }

    std::string meshName(unsigned i) const { return s_->meshes.at(i).name; }
    val meshPositions(unsigned i) const { return view(s_->meshes.at(i).positions); }
    val meshNormals(unsigned i) const { return view(s_->meshes.at(i).normals); }
    val meshTriangleNormals(unsigned i) const { return view(s_->meshes.at(i).triangle_normals); }
    val meshColors(unsigned i) const { return view(s_->meshes.at(i).colors); }
    val meshIndices(unsigned i) const { return view(s_->meshes.at(i).indices); }
    // Face groups as flat [first, count, rgba] triples.
    val meshGroups(unsigned i) const {
        std::vector<std::uint32_t> g;
        for (const auto& f : s_->meshes.at(i).groups)
            g.insert(g.end(), {f.first, f.count, std::uint32_t(f.color.r) | f.color.g << 8 | f.color.b << 16 | std::uint32_t(f.color.a) << 24});
        return val::array(g);
    }
    unsigned meshColor(unsigned i) const {
        const Color& c = s_->meshes.at(i).color;
        return std::uint32_t(c.r) | c.g << 8 | c.b << 16 | std::uint32_t(c.a) << 24;
    }
    int meshKind(unsigned i) const { return int(s_->meshes.at(i).kind); }
    int meshTopology(unsigned i) const { return int(s_->meshes.at(i).topology); }

    val polylinePoints(unsigned i) const { return view(s_->polylines.at(i).points); }
    unsigned polylineColor(unsigned i) const {
        const Color& c = s_->polylines.at(i).color;
        return std::uint32_t(c.r) | c.g << 8 | c.b << 16 | std::uint32_t(c.a) << 24;
    }

    std::string nodeName(unsigned i) const { return s_->nodes.at(i).name; }
    val nodeTransform(unsigned i) const { return val(emscripten::typed_memory_view(16, s_->nodes.at(i).transform.data())); }
    val nodeMeshes(unsigned i) const { return view(s_->nodes.at(i).meshes); }
    val nodePolylines(unsigned i) const { return view(s_->nodes.at(i).polylines); }
    val nodeChildren(unsigned i) const { return view(s_->nodes.at(i).children); }
    // The viewer's display file (cadcore/viewmesh.hpp, KINS v2) as a copy in a JS Uint8Array.
    val viewMesh() const {
        const ViewMesh v = view_mesh(*s_);
        val a = val::global("Uint8Array").new_(v.bytes.size());
        a.call<void>("set", val(emscripten::typed_memory_view(v.bytes.size(), v.bytes.data())));
        return a;
    }
    // Parts shown from their exact B-rep: how many are waiting for triangles, the IR of one (a Uint8Array to mesh with
    // kernel/cgmir), and its triangles once meshed (positions, indices, triangles per face).
    unsigned brepCount() const { return unsigned(s_->brep_parts.size()); }
    val brepIr(unsigned i) const { return view(s_->brep_parts.at(i).ir); }
    void attachBrep(unsigned i, const val& pos, const val& tri, const val& faces) {
        s_->attach_brep_mesh(i, vec<float>(pos), vec<std::uint32_t>(tri), vec<std::uint32_t>(faces));
    }
    // The scene as the pieces `cgmir::view::merge` writes together (cadcore/viewmesh.hpp): { pos, tri, face, faces, tree,
    // breps: [{ index, world: Float64Array(16), warning }] }. The IR of a part is read with brepIr(index).
    val viewParts() const {
        ViewParts p = view_parts(*s_);
        val o = val::object();
        const auto copy = [](const auto& v) {
            using T = typename std::decay_t<decltype(v)>::value_type;
            val a = val::global(std::is_same_v<T, float> ? "Float32Array" : "Uint32Array").new_(v.size());
            if (!v.empty()) a.call<void>("set", val(emscripten::typed_memory_view(v.size(), v.data())));
            return a;
        };
        o.set("pos", copy(p.pos)); o.set("tri", copy(p.tri)); o.set("face", copy(p.face));
        o.set("faces", p.faces); o.set("tree", p.tree);
        val bs = val::array();
        for (const auto& b : p.breps) {
            val e = val::object();
            e.set("index", unsigned(b.brep));
            val w = val::global("Float64Array").new_(16);
            w.call<void>("set", val(emscripten::typed_memory_view(16, b.world.data())));
            e.set("world", w); e.set("warning", b.warning);
            bs.call<void>("push", e);
        }
        o.set("breps", bs);
        return o;
    }
    val nodeProperties(unsigned i) const {
        val a = val::array();
        for (const auto& [k, v] : s_->nodes.at(i).properties) {
            val p = val::array();
            p.call<void>("push", k);
            p.call<void>("push", v);
            a.call<void>("push", p);
        }
        return a;
    }

private:
    static val strings(const std::vector<std::string>& v) {
        val a = val::array();
        for (const auto& s : v) a.call<void>("push", s);
        return a;
    }
    std::shared_ptr<Scene> s_;
};

// Bytes of a JS Uint8Array, copied into the module heap once (the decoder needs them contiguous in WASM memory).
std::vector<std::uint8_t> bytes_of(const val& u8) {
    std::vector<std::uint8_t> v(u8["length"].as<size_t>());
    val(emscripten::typed_memory_view(v.size(), v.data())).call<void>("set", u8);
    return v;
}

// resolver(path) -> Uint8Array | null | undefined; lister() -> string[]; locator(documentId) -> path | null.
// A decode is single-threaded here (JS callbacks cannot run from other threads).
SceneHandle decode_js(const val& bytes, const std::string& filename, const val& resolver, const val& lister, const val& locator) {
    DecodeOptions o;
    o.threads = 1;
    o.exact_brep = true;   // parts without stored tessellation hand their B-rep to the page (Scene::brep_parts)
    if (resolver.typeOf().as<std::string>() == "function")
        o.load_resource = [resolver](std::string_view path) -> std::optional<Resource> {
            val r = resolver(std::string(path));
            if (r.isNull() || r.isUndefined()) return std::nullopt;
            return Resource(bytes_of(r));
        };
    if (lister.typeOf().as<std::string>() == "function")
        o.list_resources = [lister]() {
            std::vector<std::string> out;
            val a = lister();
            for (unsigned i = 0, n = a["length"].as<unsigned>(); i < n; ++i) out.push_back(a[i].as<std::string>());
            return out;
        };
    if (locator.typeOf().as<std::string>() == "function")
        o.locate_document = [locator](std::string_view id) -> std::optional<std::string> {
            val r = locator(std::string(id));
            if (r.isNull() || r.isUndefined()) return std::nullopt;
            return r.as<std::string>();
        };
    auto data = bytes_of(bytes);
    try {
        return SceneHandle(decode(ByteView(data.data(), data.size()), filename, o));
    } catch (const std::exception& e) {
        throw std::runtime_error(e.what());
    }
}

// Content id of a CATIA document (what links name it by), from the file's first bytes; "" when not a CATIA document.
std::string document_id_js(const val& head) {
    auto b = bytes_of(head);
    const auto id = catia_document_id(ByteView(b.data(), b.size()));
    return id ? std::string(*id) : std::string();
}

}  // namespace

EMSCRIPTEN_BINDINGS(cadcore) {
    emscripten::class_<SceneHandle>("Scene")
        .function("format", &SceneHandle::format).function("unitToMm", &SceneHandle::unitToMm)
        .function("hash", &SceneHandle::hash)
        .function("meshCount", &SceneHandle::meshCount).function("polylineCount", &SceneHandle::polylineCount)
        .function("nodeCount", &SceneHandle::nodeCount)
        .function("warnings", &SceneHandle::warnings).function("notes", &SceneHandle::notes)
        .function("meshName", &SceneHandle::meshName).function("meshPositions", &SceneHandle::meshPositions)
        .function("meshNormals", &SceneHandle::meshNormals).function("meshTriangleNormals", &SceneHandle::meshTriangleNormals)
        .function("meshColors", &SceneHandle::meshColors).function("meshIndices", &SceneHandle::meshIndices)
        .function("meshGroups", &SceneHandle::meshGroups).function("meshColor", &SceneHandle::meshColor)
        .function("meshKind", &SceneHandle::meshKind).function("meshTopology", &SceneHandle::meshTopology)
        .function("polylinePoints", &SceneHandle::polylinePoints).function("polylineColor", &SceneHandle::polylineColor)
        .function("nodeName", &SceneHandle::nodeName).function("nodeTransform", &SceneHandle::nodeTransform)
        .function("nodeMeshes", &SceneHandle::nodeMeshes).function("nodePolylines", &SceneHandle::nodePolylines)
        .function("brepCount", &SceneHandle::brepCount).function("brepIr", &SceneHandle::brepIr).function("attachBrep", &SceneHandle::attachBrep)
        .function("viewMesh", &SceneHandle::viewMesh).function("viewParts", &SceneHandle::viewParts).function("nodeChildren", &SceneHandle::nodeChildren).function("nodeProperties", &SceneHandle::nodeProperties);
    emscripten::function("decode", &decode_js);
    emscripten::function("documentId", &document_id_js);
}
