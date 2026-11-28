// CATProduct decoder against ground truth: the occurrence tables of STEP exports of the same
// assemblies (see assembly_gt.hpp).
#include <filesystem>
#include <string>

#include "assembly_gt.hpp"
#include "harness.hpp"
#include "support/fixtures.hpp"

namespace fs = std::filesystem;

namespace {

// The only accepted losses are linked parts that store no tessellation (exact B-rep only),
// a CATPart limitation tracked by the corpus run, not an assembly one.
bool brep_only(const std::string& w) { return w.find("exact B-rep only") != std::string::npos || w.find("no stored tessellation") != std::string::npos; }

}  // namespace

TEST_CASE("CATProduct assemblies match the STEP exports of the same products") {
    using testsupport::local;
    for (const char* key : {"assembly.1", "assembly.2", "assembly.3", "assembly.4"})
        gt::check_assembly(local(key), local(std::string(key) + ".occurrences"), "catproduct", brep_only);
}

namespace {

// Indented outline of the decoded tree: node names (file names for linked documents) and
// non-zero translations.
std::string outline(const cadcore::Scene& s) {
    std::string out;
    auto walk = [&](auto&& self, std::uint32_t n, int depth) -> void {
        std::string name = s.nodes[n].name;
        if (const auto slash = name.rfind('/'); slash != std::string::npos) name = name.substr(slash + 1);
        out += std::string(std::size_t(depth) * 2, ' ') + name;
        const auto& t = s.nodes[n].transform;
        if (t[12] != 0 || t[13] != 0 || t[14] != 0) out += " @" + std::to_string(t[12]) + "," + std::to_string(t[13]) + "," + std::to_string(t[14]);
        out += "\n";
        for (auto c : s.nodes[n].children) self(self, c, depth + 1);
    };
    walk(walk, 0, 0);
    return out;
}

}  // namespace

// CATIA R11-era products (SPEC containers in the Data stream; formats/catia/spec.hpp). No STEP
// export of these samples exists, so this is a regression check of the decoded structure against
// outlines recorded when the decoding was verified: every linked instance resolves (by document UUID)
// to the document file whose name the instance carries, and the placements are the _Position values
// stored in the files. Product versions covered: 9, 19 (linked sub-product), local references with placements.
TEST_CASE("CATProduct R11 SPEC containers decode to their assembly trees") {
    for (const char* key : {"spec.1", "spec.2", "spec.3"}) {
        const fs::path p = testsupport::local(key);
        CAPTURE(key);
        const auto bytes = gt::read_file(p);
        cadcore::Scene s;
        REQUIRE_NOTHROW(s = cadcore::decode(cadcore::ByteView(bytes.data(), bytes.size()), p.filename().string(), gt::folder_options(p.parent_path())));
        CHECK(s.format == "catproduct");
        // recorded outlines end with a newline
        CHECK(outline(s) == testsupport::local_text(std::string(key) + ".tree") + "\n");
    }
}
