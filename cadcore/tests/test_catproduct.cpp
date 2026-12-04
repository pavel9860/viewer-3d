// CATProduct decoder against ground truth: the occurrence tables of STEP exports of the same
// assemblies (see assembly_gt.hpp).
#include <cstdint>
#include <filesystem>
#include <functional>
#include <string>
#include <vector>

#include "assembly_gt.hpp"
#include "cadcore/error.hpp"
#include "formats/catia/spec.hpp"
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

// --- SPEC grammar on synthetic containers --------------------------------------------------------
//
// Byte-level cases of the SPEC container grammar (formats/catia/spec.hpp), built here from the
// rules alone: no sample data. `Spec` writes a container of a given version the way the grammar
// says; each case changes the bytes of one rule and checks what the decoder takes from them.

namespace {

using cadcore::DecodeError;
using namespace cadcore::formats::catia;

struct Spec {
    int v;
    std::vector<std::uint8_t> b;
    std::vector<std::string> names;  // the name table, as the decoder numbers it

    explicit Spec(int version, unsigned highest = 10) : v(version) {
        for (char c : std::string("SPEC")) u8(std::uint8_t(c));
        compact(unsigned(version)).compact(0);  // version, compact
        if (v >= 19) u8(0xfe);
        compact(highest);
    }
    Spec& u8(unsigned x) { b.push_back(std::uint8_t(x)); return *this; }
    Spec& compact(unsigned n) { return u8(0x81 + n); }  // numbers below 80: one byte
    Spec& u32(std::uint32_t x) { for (int i = 0; i < 4; ++i) u8((x >> (8 * i)) & 0xff); return *this; }
    // inline the first time (length + 1, bytes), a reference to the table afterwards
    Spec& name(const std::string& s) {
        for (std::size_t i = 0; i < names.size(); ++i)
            if (names[i] == s) return u8(0x34 + unsigned(i));
        names.push_back(s);
        u8(unsigned(s.size()) + 1);
        for (char c : s) u8(std::uint8_t(c));
        return *this;
    }
    Spec& blob() { return u8(0xe5).u32(2).u8(0x11).u8(0x03); }
    Spec& link() { return blob().compact(4); }  // e5 <blob> <compact>

    // An object without startup names; `chunks` writes its chunk list (without the closing fe).
    Spec& object(const std::string& nm, unsigned id, const std::function<void()>& chunks = {}) {
        u8(0).name(nm);
        for (int i = 0; i <= (v <= 12 ? 1 : 2); ++i) compact(1);  // handle, time stamps
        u8(0x80).u32(0).u8(0);                                    // 80 <5 bytes>
        u8(0x02);                                                 // kind
        if (v >= 19) u8(0);
        u8(0xea).u32(id);
        if (v >= 26) name("origin");
        if (v >= 10) compact(0);  // container names of the startup
        compact(0);               // startup
        if (chunks) chunks();
        return u8(0xfe);
    }
    // attribute, head, e8 <flags> <code> [e9: extra] <qualifier>, no inline value; from version 12 the closing
    // field: a name, or fe
    Spec& chunk(const std::string& attr, unsigned flags, unsigned code, const std::string& qualifier, const std::string& closing = "", int extra = -1) {
        name(attr).compact(0);
        u8(extra < 0 ? 0xe8 : 0xe9).u8(flags).u8(code);
        if (extra >= 0) u8(unsigned(extra));
        name(qualifier).u8(0xfe);
        if (v >= 12) closing.empty() ? u8(0xfe) : name(closing);
        return *this;
    }
    // Ends the objects, writes the relation blocks (`blocks`) and an empty property table; returns the bytes.
    std::vector<std::uint8_t> finish(const std::function<void()>& blocks) {
        u8(0xde);
        blocks();
        u8(0xfe);
        return b;
    }
    // a relation block with no relations: head 0a (a number), the number, fe (no extra field), fe (end)
    Spec& empty_block() { return u8(0x0a).compact(5).u8(0xfe).u8(0xfe); }
};

constexpr unsigned kArray = 0x20, kLinks = 0x18;

Stream parse(const std::vector<std::uint8_t>& bytes) { return parse_spec_container(cadcore::ByteView(bytes.data(), bytes.size()), 0, false); }

bool fails(const std::vector<std::uint8_t>& bytes) {
    try { parse(bytes); } catch (const DecodeError&) { return true; }
    return false;
}

// Object 2 holds the list "Items" (count 2, index 0, ids 1 and 2; from version 26 a tag after each).
std::vector<std::uint8_t> two_objects(int v) {
    Spec s(v);
    s.object("Root", 1).object("Part", 2, [&] { s.chunk("Items", kArray, kLinks, "q"); });
    return s.finish([&] {
        s.empty_block();
        s.u8(0x0a).compact(6).u8(0xfe);  // head 0a, number 6, no extra field
        s.name("Items").compact(2).compact(0);
        for (unsigned id : {1u, 2u}) { s.compact(id); if (v >= 26) s.compact(9); }
        s.u8(0xfe).u8(0xfe);
    });
}

}  // namespace

TEST_CASE_L("SPEC: one grammar decodes the containers of every version", "grammar") {
    for (int v : {5, 9, 10, 12, 13, 18, 19, 25, 26, 40}) {
        CAPTURE(v);
        Stream s;
        REQUIRE_NOTHROW(s = parse(two_objects(v)));
        CHECK(s.spec_version == v);
        REQUIRE(s.objects.size() == 2);
        CHECK((s.objects[0].id == 1 && s.objects[1].id == 2));
        CHECK(s.name(s.objects[0].name) == "Root");
        REQUIRE(s.objects[1].rels.size() == 1);
        CHECK(s.name(s.objects[1].rels[0].attr) == "Items");
        CHECK((s.objects[1].rels[0].objects == std::vector<std::uint32_t>{1, 2}));
        CHECK(s.objects[1].header.size() == 1);
    }
}

TEST_CASE_L("SPEC version 26 adds a name after the object id and a tag after each list element", "grammar") {
    for (int v : {25, 26}) {
        const Stream s = parse(two_objects(v));
        bool origin = false;
        for (const auto& n : s.names) origin |= n == "origin";
        CHECK(origin == (v >= 26));
    }
    auto bytes = two_objects(26);
    bytes[4] = 0x81 + 25;  // the same bytes read as version 25: the name and the tags are then unread bytes
    CHECK(fails(bytes));
}

TEST_CASE_L("SPEC relation block: the head byte says which fields follow", "grammar") {
    struct Tok { char kind; unsigned n; };  // number, index (fd <n>), blob
    struct Case { unsigned head; std::function<void(Spec&)> fields; std::vector<Tok> want; };
    const std::vector<Case> cases = {
        {0x00, [](Spec& s) { s.compact(3); }, {{'n', 3}}},                                            // index 0: the index is written next
        {0x00, [](Spec& s) { s.u8(0xfd).compact(3); }, {{'i', 3}}},                                   // ... as fd <n>
        {0x08, [](Spec&) {}, {}},                                                                     // index 1, no flag: no field
        {0x0a, [](Spec& s) { s.compact(4); }, {{'n', 4}}},                                            // bit 1: a number
        {0x09, [](Spec& s) { s.compact(4); }, {{'n', 4}}},                                            // bit 0: the startup
        {0x09, [](Spec& s) { s.blob().compact(4); }, {{'b', 0}, {'n', 4}}},                           // ... <link> <n> in another document
        {0x0c, [](Spec& s) { s.blob().compact(4); }, {{'b', 0}, {'n', 4}}},                           // bit 2: a reference, likewise
        {0x0f, [](Spec& s) { s.compact(1).compact(2).compact(3); }, {{'n', 1}, {'n', 2}, {'n', 3}}},  // startup, number, reference
        {0x01, [](Spec& s) { s.compact(7).compact(8); }, {{'n', 7}, {'n', 8}}},                       // index 0 and the startup: two fields
    };
    for (const Case& c : cases) {
        for (bool extra : {false, true}) {  // the last field of the header: fe, or a number
            CAPTURE(c.head);
            CAPTURE(extra);
            Spec s(19);
            s.object("Root", 1).object("Part", 2);
            const auto bytes = s.finish([&] {
                s.u8(c.head);
                c.fields(s);
                if (extra) s.compact(9); else s.u8(0xfe);
                s.u8(0xfe);       // no relations
                s.empty_block();  // the next block starts where this one ended
            });
            Stream st;
            REQUIRE_NOTHROW(st = parse(bytes));
            const auto& h = st.objects[0].header;
            std::vector<Tok> want = c.want;
            if (extra) want.push_back({'n', 9});
            REQUIRE(h.size() == want.size());
            for (std::size_t i = 0; i < h.size(); ++i) {
                CHECK(h[i].is_blob == (want[i].kind == 'b'));
                CHECK(h[i].is_index == (want[i].kind == 'i'));
                if (want[i].kind != 'b') CHECK(h[i].number == want[i].n);
            }
            CHECK(st.objects[1].header.size() == 1);
        }
    }
    // a head with form bits and fe next defines the object's class: fe (fe | link) <name> fe
    Spec s(19);
    s.object("Root", 1).object("Part", 2);
    const auto bytes = s.finish([&] {
        s.u8(0x09).u8(0xfe).u8(0xfe).name("Cls").u8(0xfe);
        s.u8(0xfe).u8(0xfe);  // no extra field, no relations
        s.empty_block();
    });
    const Stream st = parse(bytes);
    CHECK(st.name(st.objects[0].cls) == "Cls");
    CHECK(st.objects[0].header.empty());
}

TEST_CASE_L("SPEC chunks end with a name or fe from version 12", "grammar") {
    for (int v : {11, 12, 19}) {
        CAPTURE(v);
        Spec s(v);
        s.object("Root", 1).object("Part", 2, [&] {
            s.chunk("A", 0, 0x1c, "q", "end1");  // closed by a name
            s.chunk("B", 0, 0x1c, "q");          // closed by fe
            s.chunk("C", 0, 0x1c, "q", "end1");  // closed by a name already in the table
        });
        Stream st;
        REQUIRE_NOTHROW(st = parse(s.finish([&] { s.empty_block(); s.empty_block(); })));
        REQUIRE(st.objects[1].chunks.size() == 3);
        CHECK(st.name(st.objects[1].chunks[2].attr) == "C");
        int closing_names = 0;
        for (const auto& n : st.names) closing_names += n == "end1";
        CHECK(closing_names == (v >= 12 ? 1 : 0));  // before version 12 the chunk has no closing field
    }
    // the first object (the catalog manager) has no closing fe: its list ends where the next object begins
    Spec s(13);
    s.object("Root", 1, [&] { s.chunk("A", 0, 0x1c, "q"); });
    s.b.pop_back();  // the list's fe
    s.object("Part", 2);
    const Stream st = parse(s.finish([&] { s.empty_block(); s.empty_block(); }));
    CHECK(st.objects[0].chunks.size() == 1);
}

TEST_CASE_L("SPEC relations: keyed and indirect lists", "grammar") {
    for (int v : {18, 19, 26}) {
        CAPTURE(v);
        Spec s(v);
        s.object("Root", 1).object("Part", 2, [&] {
            s.chunk("Keyed", kArray, kLinks, "q", "", 0x02);  // e9 descriptor, extra bit 1: keyed
            s.chunk("Indirect", kArray, kLinks, "q");
            s.chunk("Plain", kArray, kLinks, "q");
        });
        const unsigned entries = v >= 19 ? 2 : 1;
        const auto bytes = s.finish([&] {
            s.empty_block();
            s.u8(0x0a).compact(6).u8(0xfe);
            // keyed: count, index, then per entry <key name> [form: fb, or fd with a name after the link] <link>
            s.name("Keyed").compact(entries).compact(0);
            s.name("k1");
            if (v >= 19) s.u8(0xfb);
            s.link();
            if (v >= 26) s.compact(9);
            if (v >= 19) {
                s.name("k2").u8(0xfd).link().name("holder");
                if (v >= 26) s.compact(9);
            }
            // indirect: the list is kept in another attribute: fd <count> <that attribute's name>
            s.name("Indirect").u8(0xfd).compact(5).name("Keyed");
            // a plain list for contrast
            s.name("Plain").compact(1).compact(0).compact(1);
            if (v >= 26) s.compact(9);
            s.u8(0xfe).u8(0xfe);
        });
        Stream st;
        REQUIRE_NOTHROW(st = parse(bytes));
        const auto& rels = st.objects[1].rels;
        REQUIRE(rels.size() == 3);
        CHECK((rels[0].links.size() == entries && rels[0].objects.empty()));
        CHECK((rels[1].links.empty() && rels[1].objects.empty()));
        CHECK((rels[2].objects == std::vector<std::uint32_t>{1}));
        bool holder = false;
        for (const auto& n : st.names) holder |= n == "holder";
        CHECK(holder == (v >= 19));
    }
    // a keyed value of an unknown form, and one without a link, are errors
    for (unsigned form : {0xf0u, 0xfbu}) {
        Spec s(19);
        s.object("Root", 1).object("Part", 2, [&] { s.chunk("Keyed", kArray, kLinks, "q", "", 0x02); });
        CHECK(fails(s.finish([&] {
            s.empty_block();
            s.u8(0x0a).compact(6).u8(0xfe);
            s.name("Keyed").compact(1).compact(0).name("k1").u8(form).compact(3);  // no e5 link
            s.u8(0xfe).u8(0xfe);
        })));
    }
}
