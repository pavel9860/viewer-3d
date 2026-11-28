#include "support/encode_adapter.hpp"

#ifdef CADCORE_HAS_ENCODE

#include <map>

#include "cadcore/encode.hpp"

namespace testsupport::rt {

Capability capability_of(const std::string& encoder, const std::string& variant) {
    // id[/variant-prefix] -> capability; the longest matching key wins. Unknown encoders are strict.
    static const std::map<std::string, Capability> table = {
        // colors tree names normals properties polylines groups unit position
        {"stl", {false, false, false, false, false, false, false, false, 0}},
        {"obj", {false, false, true, true, false, true, false, false, 0}},
        {"ply", {true, false, false, true, false, false, false, false, 0}},
        {"off", {true, false, false, false, false, false, false, false, 0}},
        {"gltf", {true, true, true, true, false, false, true, true, 0}},
        {"glb", {true, true, true, true, false, false, true, true, 0}},
        {"3mf", {true, true, true, false, false, false, true, true, 0}},
        {"dxf", {true, true, true, false, false, true, true, true, 0}},
    };
    const std::string key = encoder + "/" + variant;
    const Capability* best = nullptr;
    std::size_t best_len = 0;
    for (const auto& [k, c] : table)
        if ((key.rfind(k, 0) == 0) && k.size() >= best_len) { best = &c; best_len = k.size(); }
    return best ? *best : Capability{};
}

std::vector<Pair> encoder_pairs() {
    std::vector<Pair> out;
    for (const cadcore::Encoder* enc : cadcore::encoders()) {
        std::vector<std::string> variants;
        for (auto v : enc->info().variants) variants.emplace_back(v);
        if (variants.empty()) variants.emplace_back();  // one form
        for (const std::string& v : variants) {
            const std::string id(enc->info().id);
            const Capability cap = capability_of(id, v);
            Pair p;
            p.name = v.empty() ? id : id + "/" + v;
            p.encode = [enc, v](const cadcore::Scene& scene, unsigned threads) {
                cadcore::EncodeOptions opt;
                opt.variant = v;
                opt.threads = threads;
                cadcore::EncodeResult r = enc->encode(scene, opt);
                Encoded out;
                for (auto& f : r.files) out.files.push_back({std::move(f.path), std::move(f.bytes)});
                for (const auto& l : r.losses) out.losses.push_back(l.feature + ": " + l.detail);
                return out;
            };
            // The loss features (Loss::feature) an encoder may report for what the format does not hold;
            // "body-kind" (solid/surface) is a CATIA notion no mesh format stores; "topology": a mesh without triangles is read back as a point cloud (reported by the encoder).
            p.allowed_losses = {"body-kind", "topology"};
            auto allow = [&](bool held, std::initializer_list<const char*> features) {
                if (!held) p.allowed_losses.insert(p.allowed_losses.end(), features.begin(), features.end());
            };
            allow(cap.colors, {"colors", "vertex-colors", "alpha", "color-precision"});
            allow(cap.groups, {"groups", "group-boundaries"});
            allow(cap.tree, {"node-tree", "transforms", "unreferenced-meshes", "unreferenced-polylines", "mesh-boundaries"});
            allow(cap.unit, {"units"});
            allow(cap.names, {"mesh-names"});
            allow(cap.normals, {"normals"});
            allow(cap.properties, {"node-properties"});
            allow(cap.polylines, {"polylines", "polyline-vertices", "line-color"});
            CompareOptions& o = p.expect;
            o.position = cap.position;
            o.triangle_set = true;
            o.triangle_colors = cap.colors;
            o.names = cap.names;
            o.tree = cap.tree;
            o.normals = cap.normals;
            o.properties = cap.properties;
            o.polylines = cap.polylines;
            o.vertex_colors = o.mesh_color = cap.colors;
            o.groups = cap.groups;
            o.kinds = false;  // body kind (solid/surface) is a CATIA notion
            o.unit = 1e-9;
            o.unit_check = cap.unit;
            if (!cap.tree) p.project = [](const cadcore::Scene& s) { return flatten(s); };
            out.push_back(std::move(p));
        }
    }
    return out;
}

}  // namespace testsupport::rt

#endif
