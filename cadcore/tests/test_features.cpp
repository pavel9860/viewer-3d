// Feature records of a part container (formats/catia/features.hpp) from synthetic OSMX streams, and their scene tree field.
#include <algorithm>
#include <cstring>

#include "cadcore/viewmesh.hpp"
#include "encode/catpart/osmx.hpp"
#include "formats/catia/features.hpp"
#include "harness.hpp"

namespace ox = cadcore::enc::catpart::osmx;
using cadcore::ByteView;
using K = ox::Value::K;

namespace {

ox::Value num(std::uint64_t n) { ox::Value v; v.k = K::Int; v.n = n; return v; }

ox::Attribute attr(const std::string& n, ox::Bytes type, ox::Value one) {
    ox::Attribute a;
    a.name = n; a.key = 3; a.type = std::move(type); a.type_name = ""; a.one = std::move(one);
    return a;
}

ox::Object object(const std::string& cls, const std::string& name, std::uint32_t id) {
    ox::Object o;
    o.header.cls = cls; o.header.name = name; o.header.id = id;
    o.relation = ox::Relation{};
    o.ext = std::vector<ox::ExtEntry>{};
    return o;
}

ox::Document document() {
    ox::Document d;
    d.options = {'N', 'O', 'T'};
    d.release = {'V', '5', 'R', '2', '8'};
    d.ls = 5;
    d.links_count = 0;
    ox::Object part = object("MechanicalPart", "Bracket", 2);
    ox::Value len; len.k = K::F64; len.d = 25.4;
    part.attrs.push_back(attr("Depth", {0xe8, 0xc0, 0x07}, len));
    part.attrs.push_back(attr("Mode", {0xe8, 0xc0, 0x1c}, num(4)));
    part.attrs.push_back(attr("Unset", {0xe8, 0xc0, 0x17}, ox::Value{}));
    ox::Value one; one.k = K::Const; one.n = 0xe7;
    part.attrs.push_back(attr("Flag", {0xe8, 0xc0, 0x07}, one));
    auto list = attr("_FtrList", {0xe8, 0xe0, 0x1a}, {});
    list.list.present = false;
    part.attrs.push_back(list);
    part.attrs.push_back(attr("Properties", {0xe8, 0xc0, 0x17}, ox::Value{}));
    part.attrs.push_back(attr("Elsewhere", {0xe8, 0xc0, 0x17}, ox::Value{}));
    ox::RelValue ftr; ftr.name = "_FtrList"; ftr.is_list = true; ftr.items = {num(3), num(4)}; ftr.item_c = {0, 0};
    ox::RelValue other; other.name = "Properties"; other.one = num(4);
    ox::RelValue far; far.name = "Elsewhere"; far.one = num(99);
    ox::Relation rel; rel.f = 0; rel.values = {ftr, other, far};
    part.relation = rel;
    part.ext = std::vector<ox::ExtEntry>{{"FromArtToShape", 2, num(1)}};
    ox::Object plane = object("GSMPlane", "xy-plane", 3);
    ox::Object param = object("LENGTH", "Thickness", 4);
    param.kind = 2;
    ox::Param p; p.kind = 7; p.unit = "LENGTH"; p.value = len;
    param.trailer.param = p; param.trailer.has_stamp = true; param.trailer.stamp = 5;
    d.objects = {part, plane, param};
    d.count = 4;
    return d;
}

}  // namespace

TEST_CASE_L("features: objects become records with type, name, parameters and the containment list", "unit") {
    const ox::Bytes s = ox::build(document());
    const auto pf = cadcore::formats::catia::features_of_stream(ByteView(s.data(), s.size()));
    CHECK(pf.complete);
    CHECK(pf.release == "V5R28");
    REQUIRE(pf.features.size() == 3);
    const auto& part = pf.features[0];
    CHECK(part.type == "MechanicalPart" && part.name == "Bracket" && part.id == 2);
    CHECK(part.parent == -1);
    CHECK((part.children == std::vector<std::int32_t>{1, 2}));
    CHECK(pf.features[1].parent == 0 && pf.features[2].parent == 0);
    // attributes with a value only; the constant e7 of a real is 1
    REQUIRE(part.params.size() == 4);
    CHECK(part.params[0].name == "Depth" && part.params[0].value == "25.4");
    CHECK(part.params[1].name == "Mode" && part.params[1].value == "4");
    CHECK(part.params[2].name == "Flag" && part.params[2].value == "1");
    CHECK(part.params[3].name == "FromArtToShape" && part.params[3].type == "extension 2" && part.params[3].value == "1");
    // links: a target in the container by index, one outside it as text
    REQUIRE(part.links.size() == 2);
    CHECK(part.links[0].attr == "Properties" && part.links[0].to == std::vector<std::int32_t>{2});
    CHECK(part.links[1].attr == "Elsewhere" && part.links[1].to.empty() && part.links[1].other == "#99");
    // a knowledgeware parameter
    const auto& len = pf.features[2];
    CHECK(len.kind == 2 && len.type == "LENGTH");
    REQUIRE(len.params.size() == 1);
    CHECK(len.params[0].name == "value" && len.params[0].unit == "LENGTH" && len.params[0].value == "25.4");
}

TEST_CASE_L("features: a stream the semantic decode refuses is read as an outline, unknown objects listed", "unit") {
    ox::Bytes s = ox::build(document());
    // an object frame of kind 3 (no header) added at the end of the objects frame: 7c 05 <u32 7> 03
    std::size_t at = 0;
    for (; at + 6 < s.size(); ++at)
        if (s[at] == 0x7c && s[at + 1] == 0x04) break;
    REQUIRE(at + 6 < s.size());
    std::uint32_t len;
    std::memcpy(&len, &s[at + 2], 4);
    const std::size_t end = at + len;  // after the frame; its last byte is the objects end marker de
    REQUIRE(s[end - 1] == 0xde);
    const ox::Bytes extra = {0x7c, 0x05, 7, 0, 0, 0, 3};
    s.insert(s.begin() + std::ptrdiff_t(end - 1), extra.begin(), extra.end());
    len += 7;
    std::memcpy(&s[at + 2], &len, 4);
    // the offset of the name table, the u32 before the link frame (7c 0c)
    std::size_t l = 0;
    for (; l + 6 < s.size(); ++l)
        if (s[l] == 0x7c && s[l + 1] == 0x0c) break;
    REQUIRE(l >= 4);
    std::uint32_t names_at;
    std::memcpy(&names_at, &s[l - 4], 4);
    names_at += 7;
    std::memcpy(&s[l - 4], &names_at, 4);
    bool refused = false;
    try { ox::decode(ByteView(s.data(), s.size())); } catch (const cadcore::DecodeError&) { refused = true; }
    CHECK(refused);
    const auto pf = cadcore::formats::catia::features_of_stream(ByteView(s.data(), s.size()));
    CHECK(!pf.complete);
    REQUIRE(pf.features.size() == 4);
    CHECK(pf.features[0].type == "MechanicalPart" && pf.features[0].name == "Bracket" && pf.features[0].id == 2);
    CHECK(pf.features[2].type == "LENGTH" && pf.features[2].kind == 2);
    CHECK(pf.features[3].type == "unknown 3" && pf.features[3].id == 0);
    CHECK(pf.features[0].params.empty() && pf.features[0].children.empty());
}

TEST_CASE_L("features: the scene tree carries the feature list of the part node, scenes without one are unchanged", "unit") {
    cadcore::Scene plain;
    plain.format = "t";
    plain.make_flat_root("root");
    const std::string before = cadcore::view_parts(plain).tree;
    CHECK(before.find("features") == std::string::npos);
    cadcore::Scene s = plain;
    cadcore::PartFeatures pf;
    pf.container = "CATPrtCont"; pf.release = "V5R28";
    cadcore::Feature f;
    f.id = 2; f.type = "MechanicalPart"; f.name = "P\"1"; f.params.push_back({"Depth", "", "25.4", ""});
    pf.features.push_back(f);
    s.part_features.push_back(pf);
    const std::string after = cadcore::view_parts(s).tree;
    const std::string field = "\"features\":{\"container\":\"CATPrtCont\",\"release\":\"V5R28\",\"complete\":true,\"list\":[{\"id\":2,\"kind\":0,\"type\":\"MechanicalPart\",\"name\":\"P\\\"1\",\"parent\":-1,\"kids\":[],\"params\":[[\"Depth\",\"\",\"25.4\",\"\"]],\"links\":[]}]}";
    CHECK(after.find(field) != std::string::npos);
    // removing the field gives the old tree
    std::string cut = after;
    const auto p = cut.find(',' + field);
    REQUIRE(p != std::string::npos);
    cut.erase(p, field.size() + 1);
    CHECK(cut == before);
}
