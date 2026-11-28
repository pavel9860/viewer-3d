// Encode -> decode cycles for every encoder variant: nothing the format can hold may be lost, the
// output is deterministic, independent of the thread count, and a second cycle changes nothing
// (see support/roundtrip.hpp for the stages). Built when include/cadcore/encode.hpp exists.
#ifdef CADCORE_HAS_ENCODE

#include <set>

#include "cadcore/encode.hpp"
#include <algorithm>
#include "harness.hpp"
#include "support/encode_adapter.hpp"
#include "support/roundtrip.hpp"
#include "testgen/testgen.hpp"

using namespace testsupport::rt;

namespace {

// Analytic scenes: the canonical models (without the dense one) and a mid-size grid and instance set.
std::vector<Input> cycle_inputs() {
    std::vector<cadcore::testgen::Model> models = cadcore::testgen::canonical_models();
    models.erase(std::remove_if(models.begin(), models.end(), [](const auto& m) { return m.name == "dense_cylinder35k"; }), models.end());
    models.push_back(cadcore::testgen::grid_model(40, false));
    models.push_back(cadcore::testgen::grid_model(24, true));
    models.push_back(cadcore::testgen::instances_model(200));
    std::vector<Input> in;
    for (const auto& m : models) in.push_back({m.name, scene_from_model(m)});
    return in;
}

}  // namespace

TEST_CASE("encoders: ids are unique, every variant is listed, find_encoder agrees with encoders()") {
    std::set<std::string> ids;
    for (const cadcore::Encoder* e : cadcore::encoders()) {
        const std::string id(e->info().id);
        CAPTURE(id);
        CHECK(ids.insert(id).second);
        CHECK(!e->info().variants.empty());
        CHECK(cadcore::find_encoder(id) == e);
    }
    CHECK(!ids.empty());
}

TEST_CASE("encode -> decode: every encoder variant keeps everything its format can hold") {
    const std::vector<Input> inputs = cycle_inputs();
    for (const Pair& pair : encoder_pairs()) check_pair(pair, inputs);
}

#endif
