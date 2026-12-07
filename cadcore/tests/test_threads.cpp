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

namespace {

// A text of several megabytes (OBJ reads it in pieces with more than one thread) that uses what crosses pieces: negative
// indices, normals by index and by negative index, objects, groups, materials, colours, polygons, lines and points.
std::string big_obj() {
    std::string t = "mtllib none.mtl\n";
    for (int block = 0; block < 9000; ++block) {
        t += block % 7 == 0 ? "o part" + std::to_string(block) + "\n" : block % 5 == 0 ? "g grp\n" : "";
        if (block % 3 == 0) t += "usemtl m" + std::to_string(block % 4) + "\n";
        for (int i = 0; i < 12; ++i) {
            t += "v " + std::to_string(block) + "." + std::to_string(i) + " " + std::to_string(i * 0.25) + " -" + std::to_string(i) + ".5e-1";
            t += block % 11 == 0 ? " 0.5 0.25 1\n" : "\n";
            t += "vn 0 " + std::to_string(i % 3) + " 1\n";
        }
        t += "f -12 -11 -10\nf -9//-9 -8//-8 -7//-7\nf -6/1/-6 -5/2/-4 -4/3/-5 -3/4/-3\n";
        const int base = block * 12;
        t += "f " + std::to_string(base + 1) + "//" + std::to_string(base + 2) + " " + std::to_string(base + 2) + "//" + std::to_string(base + 2) + " " +
             std::to_string(base + 3) + "//" + std::to_string(base + 1) + "\n";
        t += "# comment line\n  f " + std::to_string(base + 4) + " " + std::to_string(base + 5) + " " + std::to_string(base + 6) + " # trailing\n";
        if (block % 13 == 0) t += "l -1 -2 -3\np -1 -2\n";
        if (block % 17 == 0) t += "f 1 2\n";
    }
    return t;
}

}  // namespace

TEST_CASE("OBJ read in pieces on several threads gives the scene and errors of one piece") {
    const std::string text = big_obj();
    REQUIRE(text.size() > (3u << 20));
    auto run = [&](const std::string& t, unsigned threads, Scene& out) -> std::string {
        DecodeOptions o;
        o.threads = threads;
        try {
            out = decode(ByteView(t.data(), t.size()), "x.obj", o);
        } catch (const DecodeError& e) {
            return e.what();
        }
        return "";
    };
    CompareOptions exact;
    exact.format = true;
    exact.notes = MessageRule::Equal;
    Scene one, many;
    CHECK(run(text, 1, one).empty());
    CHECK(run(text, 4, many).empty());
    CHECK(one.meshes.size() > 300);
    const auto d = first_difference(one, many, exact);
    const std::string what = d ? to_string(*d) : "";
    CAPTURE(what);
    CHECK(!d.has_value());
    // errors: an index out of range late in the text; an index out of range in an early piece and a malformed number in a
    // later one (the earlier wins); malformed numbers alone
    std::string late = text + "f 1 2 999999999\n";
    std::string both = text;
    both.insert(both.find('\n', both.size() / 2) + 1, "v 1 x 2\n");
    both.insert(both.find('\n', both.size() / 5) + 1, "f 1 2 -9999999\n");
    std::string bad_number = text;
    bad_number.insert(bad_number.find('\n', bad_number.size() * 3 / 4) + 1, "f 1 2 3/\nf 4 5 q\n");
    for (const std::string* t : {&late, &both, &bad_number}) {
        Scene a, b;
        const std::string e1 = run(*t, 1, a), e4 = run(*t, 4, b);
        CAPTURE(e1);
        CHECK(!e1.empty());
        CHECK(e1 == e4);
    }
}
