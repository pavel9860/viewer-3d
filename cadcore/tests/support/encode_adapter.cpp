#include "support/encode_adapter.hpp"

#ifdef CADCORE_HAS_ENCODE

#include <algorithm>
#include <map>

#include "cadcore/encode.hpp"
#include "core/scene_compare.hpp"
#include "support/loss_model.hpp"

namespace testsupport::rt {

std::vector<Pair> encoder_pairs() {
    std::vector<Pair> out;
    for (const cadcore::Encoder* enc : cadcore::encoders()) {
        std::vector<std::string> variants;
        for (auto v : enc->info().variants) variants.emplace_back(v);
        if (variants.empty()) variants.emplace_back();  // one form
        for (const std::string& v : variants) {
            const std::string id(enc->info().id);
            const cadcore::compare::Capability cap = cadcore::compare::capability_of(id, v);
            Pair p;
            p.name = v.empty() ? id : id + "/" + v;
            p.encode = [enc, v](const cadcore::Scene& scene, unsigned threads) {
                cadcore::EncodeOptions opt;
                opt.variant = v;
                opt.threads = threads;
                cadcore::EncodeResult r = enc->encode(scene, opt);
                Encoded e;
                for (auto& f : r.files) e.files.push_back({std::move(f.path), std::vector<std::uint8_t>(f.bytes.begin(), f.bytes.end())});
                for (const auto& l : r.losses) e.losses.push_back(l.feature + ": " + l.detail);
                return e;
            };
            p.allowed_losses = cadcore::compare::allowed_losses(cap);
            p.expect = cadcore::compare::options_for(cap);
            p.expected = [id, v](const cadcore::Scene& in, const std::vector<std::string>& features, std::string& problem) { return apply_losses(in, id, v, features, problem); };
            if (cap.tree)  // a reader numbers nodes in preorder and meshes by first use
                p.project = [](const cadcore::Scene& s, const std::vector<std::string>&) { return cadcore::compare::renumbered(s); };
            else
                p.project = [](const cadcore::Scene& s, const std::vector<std::string>& reported) {
                    return cadcore::compare::flatten(s, std::find(reported.begin(), reported.end(), "topology") != reported.end());
                };
            out.push_back(std::move(p));
        }
    }
    return out;
}

}  // namespace testsupport::rt

#endif
