// Scene comparator and round-trip runner, without encoders:
//  - the comparator is tested against mutations of a known scene (each attribute class must be
//    detected at the right path, and switched off / within tolerance must pass);
//  - the runner is driven by the independent testgen writers: decode(write(model)) must equal the
//    analytic scene of the model triangle for triangle (positions, colours, orientation), a stronger
//    oracle than the area / volume / bounding-box checks of test_generated.cpp.
// Encoder cycles (Scene -> encode -> decode -> compare) are in test_roundtrip_encode.cpp.
#include <algorithm>
#include <functional>
#include <random>
#include <string>

#include "cadcore/stats.hpp"
#include "harness.hpp"
#include "support/fixtures.hpp"
#include "support/roundtrip.hpp"
#include "core/scene_compare.hpp"
#include "testgen/testgen.hpp"

using namespace cadcore;
using namespace cadcore::compare;
using namespace testsupport::rt;

namespace {

Scene cube_scene() {
    Scene s = scene_from_model(testgen::canonical_models().front());
    s.meshes[0].name = "cube";
    s.meshes[0].normals.assign(s.meshes[0].positions.size(), 0.5f);
    s.meshes[0].colors.assign(s.meshes[0].vertex_count() * 4, 7);
    s.polylines.push_back({{0, 0, 0, 1, 1, 1}, {1, 2, 3, 255}});
    s.nodes[0].properties = {{"type", "part"}};
    s.nodes[0].polylines = {0};
    s.warnings = {"w1"};
    s.notes = {"n1"};
    return s;
}

struct Mutation {
    const char* name;
    std::function<void(Scene&)> apply;
    const char* path;                         // prefix of the reported path
    std::function<void(CompareOptions&)> off; // switches the attribute class off (the difference must vanish)
};

}  // namespace

TEST_CASE("scene comparator: identical scenes have no difference, exact and as triangle sets") {
    const Scene a = cube_scene();
    CHECK(!first_difference(a, a, {}).has_value());
    CompareOptions set;
    set.triangle_set = true;
    CHECK(!first_difference(a, a, set).has_value());
}

TEST_CASE("scene comparator: every attribute class is detected at its path, and can be switched off") {
    const Mutation table[] = {
        {"position", [](Scene& s) { s.meshes[0].positions[10] += 1e-3f; }, "meshes[0].positions[3].y", nullptr},
        {"normal", [](Scene& s) { s.meshes[0].normals[4] = 0.25f; }, "meshes[0].normals[1].y", [](CompareOptions& o) { o.normals = false; }},
        {"vertex colour", [](Scene& s) { s.meshes[0].colors[9] = 8; }, "meshes[0].colors[2].g", [](CompareOptions& o) { o.vertex_colors = false; }},
        {"index", [](Scene& s) { std::swap(s.meshes[0].indices[0], s.meshes[0].indices[1]); }, "meshes[0].indices[0]", nullptr},
        {"group range", [](Scene& s) { s.meshes[0].groups[1].first += 1; }, "meshes[0].groups[1]", [](CompareOptions& o) { o.groups = false; }},
        {"group colour", [](Scene& s) { s.meshes[0].groups[0].color.b ^= 1; }, "meshes[0].groups[0].color", [](CompareOptions& o) { o.groups = false; }},
        {"mesh colour", [](Scene& s) { s.meshes[0].color.a = 1; }, "meshes[0].color", [](CompareOptions& o) { o.mesh_color = false; }},
        {"mesh name", [](Scene& s) { s.meshes[0].name = "x"; }, "meshes[0].name", [](CompareOptions& o) { o.names = false; }},
        {"body kind", [](Scene& s) { s.meshes[0].kind = BodyKind::Surface; }, "meshes[0].kind", [](CompareOptions& o) { o.kinds = false; }},
        {"topology", [](Scene& s) { s.meshes[0].topology = Topology::Points; }, "meshes[0].topology", [](CompareOptions& o) { o.kinds = false; }},
        {"mesh count", [](Scene& s) { s.meshes.emplace_back(); }, "meshes.size()", nullptr},
        {"polyline point", [](Scene& s) { s.polylines[0].points[5] = 2; }, "polylines[0].points[1].z", [](CompareOptions& o) { o.polylines = false; }},
        {"polyline colour", [](Scene& s) { s.polylines[0].color.r = 9; }, "polylines[0].color", [](CompareOptions& o) { o.polylines = false; }},
        {"node transform", [](Scene& s) { s.nodes[1].transform[13] = 3; }, "nodes[1].transform[13]", [](CompareOptions& o) { o.tree = false; }},
        {"node mesh reference", [](Scene& s) { s.nodes[1].meshes.push_back(0); }, "nodes[1].meshes", [](CompareOptions& o) { o.tree = false; }},
        {"node children", [](Scene& s) { s.nodes[0].children.clear(); }, "nodes[0].children", [](CompareOptions& o) { o.tree = false; }},
        {"node name", [](Scene& s) { s.nodes[0].name = "other"; }, "nodes[0].name", [](CompareOptions& o) { o.names = false; }},
        {"node property", [](Scene& s) { s.nodes[0].properties[0].second = "assembly"; }, "nodes[0].properties[0]", [](CompareOptions& o) { o.properties = false; }},
        {"unit", [](Scene& s) { s.unit_to_mm = 25.4; }, "unit_to_mm", nullptr},
        {"warning", [](Scene& s) { s.warnings.push_back("lost"); }, "warnings", [](CompareOptions& o) { o.warnings = MessageRule::Ignore; }},
        {"note", [](Scene& s) { s.notes.push_back("fyi"); }, "notes", [](CompareOptions& o) { o.notes = MessageRule::Ignore; }},
        {"format", [](Scene& s) { s.format = "other"; }, "format", [](CompareOptions& o) { o.format = false; }},
    };
    const Scene base = cube_scene();
    for (const Mutation& m : table) {
        CAPTURE(m.name);
        Scene changed = base;
        m.apply(changed);
        CompareOptions on;
        on.format = true;
        on.notes = MessageRule::Equal;
        const auto d = first_difference(base, changed, on);
        REQUIRE(d.has_value());
        CAPTURE(d->path);
        CHECK(d->path.rfind(m.path, 0) == 0);
        if (m.off) {
            CompareOptions off = on;
            m.off(off);
            const auto none = first_difference(base, changed, off);
            CHECK(!none.has_value());
        }
        // the comparison is symmetric in what it finds
        CHECK(first_difference(changed, base, on).has_value());
    }
}

TEST_CASE("scene comparator: tolerances are per attribute and inclusive") {
    const Scene base = cube_scene();
    auto check = [&](const char* what, auto mutate, auto set_tol, double inside, double outside) {
        CAPTURE(what);
        Scene s = base;
        mutate(s, inside);
        CompareOptions o;
        set_tol(o, inside);
        CHECK(!first_difference(base, s, o).has_value());
        CompareOptions tight;
        CHECK(first_difference(base, s, tight).has_value());
        Scene t = base;
        mutate(t, outside);
        CHECK(first_difference(base, t, o).has_value());
    };
    check("position", [](Scene& s, double d) { s.meshes[0].positions[0] += float(d); }, [](CompareOptions& o, double t) { o.position = t * 1.0001; }, 0.25, 0.5);
    check("normal", [](Scene& s, double d) { s.meshes[0].normals[0] += float(d); }, [](CompareOptions& o, double t) { o.normal = t * 1.0001; }, 0.125, 0.25);
    check("transform", [](Scene& s, double d) { s.nodes[1].transform[12] += d; }, [](CompareOptions& o, double t) { o.transform = t * 1.0001; }, 0.5, 1.0);
    check("unit", [](Scene& s, double d) { s.unit_to_mm = 1.0 + d; }, [](CompareOptions& o, double) { o.unit = 0.1; }, 0.05, 0.5);
    check("colour", [](Scene& s, double d) { s.meshes[0].groups[0].color.r = std::uint8_t(s.meshes[0].groups[0].color.r + int(d)); },
          [](CompareOptions& o, double t) { o.color = int(t); }, 2, 5);
    // NaN equals NaN only
    Scene n = base, m = base;
    n.meshes[0].positions[0] = m.meshes[0].positions[0] = std::nanf("");
    CHECK(!first_difference(n, m, {}).has_value());
    m.meshes[0].positions[0] = 0;
    CHECK(first_difference(n, m, {}).has_value());
}

TEST_CASE("scene comparator: triangle sets ignore order, corner rotation and the colour carrier, not orientation or colour") {
    const Scene base = scene_from_model(testgen::canonical_models()[1]);  // cylinder: strips, fans
    CompareOptions o;
    o.triangle_set = true;
    std::mt19937 rng(7);
    auto reorder = [&](Scene s, bool rotate) {
        Mesh& m = s.meshes[0];
        const Mesh old = m;
        std::vector<std::size_t> order(old.triangle_count());
        for (std::size_t i = 0; i < order.size(); ++i) order[i] = i;
        std::shuffle(order.begin(), order.end(), rng);
        m.indices.clear();
        m.groups.clear();
        for (std::size_t t : order) {
            std::uint32_t c[3] = {old.indices[3 * t], old.indices[3 * t + 1], old.indices[3 * t + 2]};
            if (rotate) std::rotate(c, c + 1, c + 3);
            m.indices.insert(m.indices.end(), c, c + 3);
            m.groups.push_back({std::uint32_t(m.indices.size() / 3 - 1), 1, triangle_color(old, t)});
        }
        return s;
    };
    CHECK(!first_difference(base, reorder(base, false), o).has_value());
    CHECK(!first_difference(base, reorder(base, true), o).has_value());
    // colour carried by vertices, or by the mesh instead of groups: same triangles, same colours
    {
        Scene s = base;
        Mesh& m = s.meshes[0];
        for (const FaceGroup& g : base.meshes[0].groups) (void)g;
        // one colour for the whole mesh: replace groups by the mesh colour when all groups agree
        bool uniform = true;
        for (const FaceGroup& g : m.groups) uniform &= g.color == m.groups[0].color;
        if (uniform) {
            m.color = m.groups[0].color;
            m.groups.clear();
            CHECK(!first_difference(base, s, o).has_value());
        }
    }
    // flipped winding of one triangle is a difference
    {
        Scene s = base;
        std::swap(s.meshes[0].indices[1], s.meshes[0].indices[2]);
        const auto d = first_difference(base, s, o);
        REQUIRE(d.has_value());
        CHECK(d->path.find("triangles") != std::string::npos);
    }
    // a changed colour of one face is a difference, unless colours are ignored
    {
        Scene s = base;
        s.meshes[0].groups[0].color.r ^= 0x40;
        CHECK(first_difference(base, s, o).has_value());
        CompareOptions nocolor = o;
        nocolor.triangle_colors = false;
        CHECK(!first_difference(base, s, nocolor).has_value());
    }
    // a moved vertex is within or outside the position tolerance
    {
        Scene s = base;
        s.meshes[0].positions[0] += 1e-4f;
        CHECK(first_difference(base, s, o).has_value());
        o.position = 1e-3;
        CHECK(!first_difference(base, s, o).has_value());
    }
}

TEST_CASE("scene comparator: differences() lists several, first_difference() the first in attribute order") {
    Scene a = cube_scene(), b = a;
    b.meshes[0].name = "x";
    b.meshes[0].positions[0] += 1;
    b.nodes[0].name = "y";
    b.warnings.push_back("w");
    const auto all = differences(a, b, {}, 10);
    CHECK(all.size() >= 4);
    const auto first = first_difference(a, b, {});
    REQUIRE(first.has_value());
    CHECK(first->path == "meshes[0].name");
    CHECK(differences(a, b, {}, 2).size() == 2);
}

TEST_CASE("flatten expands instances into one world-space mesh and keeps colours") {
    const auto models = testgen::canonical_models();
    const auto it = std::find_if(models.begin(), models.end(), [](const testgen::Model& m) { return m.name == "assembly3"; });
    REQUIRE(it != models.end());
    const Scene flat = flatten(scene_from_model(*it));
    REQUIRE(flat.meshes.size() == 1);
    CHECK(flat.meshes[0].triangle_count() == it->expected.triangles);
    const auto st = measure(flat);
    CHECK(testsupport::near(st.min[0], it->expected.min[0], 1e-6));
    CHECK(testsupport::near(st.max[1], it->expected.max[1], 1e-6));
}

// --- the runner on the independent writers ----------------------------------------------------------

namespace {

// What a writer's output must equal: triangles of the model in world space with their colours.
// Binary float32 and "%.9g" text hold the written float exactly; instances are written as float
// products of the transform and the point, decoded in double: within float rounding of coordinates
// of at most 100 (2^-23 * 100 < 1e-4).
Pair writer_pair(const testgen::Variant& v, const testgen::Model& model) {
    Pair p;
    p.name = v.id;
    p.encode = [&v, &model](const Scene&, unsigned) { return Encoded{v.write(model), {}}; };
    p.project = [](const Scene& s, const std::vector<std::string>&) { return flatten(s); };
    p.expect.triangle_set = true;
    p.expect.position = model.instances.empty() ? 0 : 1e-4;
    p.expect.triangle_colors = v.id.rfind("stl", 0) != 0;  // STL stores no colour
    p.expect.names = p.expect.kinds = p.expect.tree = p.expect.properties = false;
    p.expect.mesh_color = false;
    p.expect.unit = 1e-12;
    p.check_stable = p.check_threads = false;  // the writer ignores its input scene
    return p;
}

void check_writers(const std::function<bool(const testgen::Model&, const testgen::Variant&)>& pick) {
    for (const testgen::Model& model : testgen::canonical_models())
        for (const testgen::Variant& v : testgen::variants()) {
            if (!pick(model, v)) continue;
            if (v.id.rfind("catpart", 0) == 0 && !model.instances.empty()) continue;           // a CATPart has no instances
            if (v.id == "catpart-r17-counts" && model.name == "dense_cylinder35k") continue;   // u16 counts cannot hold a 70002-ref strip
            check_pair(writer_pair(v, model), {{model.name, scene_from_model(model)}});
        }
}

}  // namespace

TEST_CASE("writer cycle: every decoded triangle equals the analytic one, in every format (canonical models)") {
    check_writers([](const testgen::Model& m, const testgen::Variant&) { return m.name != "dense_cylinder35k"; });
}

TEST_CASE("writer cycle: dense model, three representative formats") {
    check_writers([](const testgen::Model& m, const testgen::Variant& v) {
        return m.name == "dense_cylinder35k" && (v.id == "stl-binary" || v.id == "glb" || v.id == "catpart-table");
    });
}

TEST_CASE("scene comparator: expand_vertices ignores vertex sharing and order, not corner values") {
    // the same triangles with every corner as its own vertex
    const Scene base = cube_scene();
    Scene split = base;
    Mesh& m = split.meshes[0];
    const Mesh& src = base.meshes[0];
    m.positions.clear();
    m.normals.clear();
    m.colors.clear();
    for (std::size_t i = 0; i < src.indices.size(); ++i) {
        const std::ptrdiff_t v = std::ptrdiff_t(src.indices[i]);
        m.positions.insert(m.positions.end(), src.positions.begin() + 3 * v, src.positions.begin() + 3 * v + 3);
        m.normals.insert(m.normals.end(), src.normals.begin() + 3 * v, src.normals.begin() + 3 * v + 3);
        m.colors.insert(m.colors.end(), src.colors.begin() + 4 * v, src.colors.begin() + 4 * v + 4);
        m.indices[i] = std::uint32_t(i);
    }
    CompareOptions o;
    CHECK(first_difference(base, split, o).has_value());  // the indexed comparison sees different arrays
    o.expand_vertices = true;
    CHECK(!first_difference(base, split, o).has_value());
    split.meshes[0].normals[10] += 0.5f;
    const auto d = first_difference(base, split, o);
    REQUIRE(d.has_value());
    CHECK(d->path.find("normal") != std::string::npos);
    o.normals = false;
    CHECK(!first_difference(base, split, o).has_value());
}

TEST_CASE("format capabilities: the presets follow the table, unknown formats are strict") {
    const Capability stl = capability_of("stl", "ascii"), ply = capability_of("ply", "ascii"), unknown = capability_of("nope", "");
    CHECK(capability_of("stl", "binary").colors);  // 5 bits per channel, no alpha
    CHECK(!capability_of("stl", "binary").color_exact);
    CHECK(!stl.colors);
    CHECK(!stl.tree);
    CHECK(ply.colors);
    CHECK(!ply.groups);
    CHECK(unknown.colors);
    CHECK(unknown.tree);
    CHECK(unknown.unit);
    auto has = [](const std::vector<std::string>& v, const char* s) { return std::find(v.begin(), v.end(), s) != v.end(); };
    CHECK(has(allowed_losses(stl), "colors"));
    CHECK(has(allowed_losses(stl), "node-tree"));
    CHECK(!has(allowed_losses(unknown), "colors"));
    CHECK(has(allowed_losses(ply), "group-boundaries"));
    CHECK(options_for(unknown).tree);
    CHECK(!options_for(stl).tree);
    CHECK(!options_for(stl, {"colors"}).vertex_colors);
    CHECK(options_for(stl).vertex_colors);  // compared unless the encoder reported the loss
}
