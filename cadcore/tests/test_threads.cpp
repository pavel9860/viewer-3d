// Thread-count independence: a decode with 1 thread and with 6 produces the same Scene, bit for
// bit (the parallel paths trigger on large inputs, so the scalable models are included).
#include "harness.hpp"
#include "support/fixtures.hpp"
#include "core/scene_compare.hpp"
#include "testgen/testgen.hpp"

using namespace cadcore;
using namespace cadcore::testgen;
using namespace cadcore::compare;

TEST_CASE("decoding with 1 thread and with 6 threads gives identical scenes, every format variant") {
    std::vector<Model> models = canonical_models();
    models.erase(std::remove_if(models.begin(), models.end(), [](const Model& m) { return m.name == "dense_cylinder35k"; }), models.end());
    models.push_back(grid_model(181, false));  // large enough for the parallel paths
    models.push_back(grid_model(64, true));
    models.push_back(instances_model(2000));
    CompareOptions exact;
    exact.format = true;
    exact.notes = MessageRule::Equal;
    for (const Model& model : models)
        for (const Variant& v : variants()) {
            if (v.id.rfind("catpart", 0) == 0 && !model.instances.empty()) continue;  // a CATPart has no instances
            CAPTURE(model.name);
            CAPTURE(v.id);
            const Files files = v.write(model);
            Scene one, many;
            REQUIRE_NOTHROW(one = testsupport::decode_files(files, 1));
            REQUIRE_NOTHROW(many = testsupport::decode_files(files, 6));
            const auto d = cadcore::compare::first_difference(one, many, exact);
            const std::string what = d ? cadcore::compare::to_string(*d) : "";
            CAPTURE(what);
            CHECK(!d.has_value());
        }
}
