#include "support/encode_adapter.hpp"

#ifdef CADCORE_HAS_ENCODE

#include <map>

#include "cadcore/encode.hpp"
#include "core/scene_compare.hpp"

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
                Encoded out;
                for (auto& f : r.files) out.files.push_back({std::move(f.path), std::move(f.bytes)});
                for (const auto& l : r.losses) out.losses.push_back(l.feature + ": " + l.detail);
                return out;
            };
            p.allowed_losses = cadcore::compare::allowed_losses(cap);
            p.expect = cadcore::compare::options_for(cap);
            if (!cap.tree) p.project = [](const cadcore::Scene& s) { return cadcore::compare::flatten(s); };
            out.push_back(std::move(p));
        }
    }
    return out;
}

}  // namespace testsupport::rt

#endif
