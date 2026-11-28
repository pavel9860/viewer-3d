#include "support/encode_adapter.hpp"

#ifdef CADCORE_HAS_ENCODE

#include <map>

#include "cadcore/encode.hpp"

namespace testsupport::rt {

Capability capability_of(const std::string& encoder, const std::string& variant) {
    // id[/variant-prefix] -> capability; the longest matching key wins. Unknown encoders are strict.
    static const std::map<std::string, Capability> table = {
        {"stl", {false, false, false, false, false, false, 0}},
        {"obj", {false, false, true, true, false, true, 0}},
        {"ply", {true, false, false, true, false, false, 0}},
        {"off", {true, false, false, false, false, false, 0}},
        {"gltf", {true, true, true, true, false, false, 0}},
        {"glb", {true, true, true, true, false, false, 0}},
        {"3mf", {true, true, true, false, false, false, 0}},
        {"dxf", {true, true, true, false, false, true, 0}},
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
    for (const cadcore::Encoder* enc : cadcore::encoders())
        for (const auto& variant : enc->info().variants) {
            const std::string e(enc->info().id), v(variant.id);
            const Capability cap = capability_of(e, v);
            Pair p;
            p.name = e + "/" + v;
            p.encode = [enc, v](const cadcore::Scene& scene, unsigned threads) {
                cadcore::EncodeOptions opt;
                opt.variant = v;
                opt.threads = threads;
                cadcore::EncodeResult r = enc->encode(scene, opt);
                Encoded out;
                for (auto& f : r.files) out.files.push_back({std::move(f.name), std::move(f.bytes)});
                out.losses = std::move(r.losses);
                return out;
            };
            CompareOptions& o = p.expect;
            o.position = cap.position;
            o.triangle_set = true;
            o.triangle_colors = cap.colors;
            o.names = cap.names;
            o.tree = cap.tree;
            o.normals = cap.normals;
            o.properties = cap.properties;
            o.polylines = cap.polylines;
            o.vertex_colors = o.groups = o.mesh_color = cap.colors;
            o.kinds = false;     // body kind (solid/surface) is a CATIA notion
            o.unit = 1e-9;
            if (!cap.tree) p.project = [](const cadcore::Scene& s) { return flatten(s); };
            out.push_back(std::move(p));
        }
    return out;
}

}  // namespace testsupport::rt

#endif
