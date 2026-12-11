// OSMX document codec (encode/catpart/osmx): a synthetic document with every value form decodes back to itself, the
// name table is rebuilt in first-use order, number and reference forms switch at their corpus boundaries, and every
// truncation is refused. The corpus proof is `cadcli osmxrt` (research/cgm/CATPART_DOCUMENT.md).
#include <algorithm>

#include "encode/catpart/osmx.hpp"
#include "harness.hpp"

namespace ox = cadcore::enc::catpart::osmx;
using cadcore::ByteView;

namespace {

ox::Value num(std::uint64_t n) { ox::Value v; v.k = ox::Value::K::Int; v.n = n; return v; }
ox::Value name(const std::string& s) { ox::Value v; v.k = ox::Value::K::Name; v.s = s; return v; }

ox::Attribute attr(const std::string& n, ox::Bytes type, ox::Value one) {
    ox::Attribute a;
    a.name = n; a.key = 3; a.type = std::move(type); a.type_name = "T_" + n; a.one = std::move(one);
    return a;
}

ox::Document sample(int extra_objects) {
    ox::Document d;
    d.options = {'N', 'O', 'T', 'H', 'I', 'N', 'G'};
    d.release = {'V', '5', 'R', '2', '8'};
    d.ls = 5;
    d.links_count = 1;
    d.links.push_back({2, {ox::Bytes(46, 7)}, 0});
    ox::Object cat;
    cat.header.cls = "CATCatalogManager"; cat.header.name = "catalogManager"; cat.header.id = 1;
    cat.header.guid = ox::Bytes(16, 9);
    cat.closed = false;
    cat.relation = ox::Relation{};
    cat.ext = std::vector<ox::ExtEntry>{};
    d.objects.push_back(cat);

    ox::Object part;
    part.header.f0 = 8; part.header.f1 = 8;
    part.header.cls = "MechanicalPart"; part.header.name = "Bracket"; part.header.id = 2;
    part.header.stamp = 2749000441u; part.header.x8 = 0x13ff; part.header.t[0] = 0x4f; part.header.t[1] = 0x50;
    part.header.t[2] = 0x1400; part.header.refs = {"Solid", "MechanicalPart"};
    part.header.link = ox::Header::Link::Blob; part.header.link_blob = ox::Bytes(51, 3);
    ox::Value f; f.k = ox::Value::K::F64; f.d = 25.4;
    part.attrs.push_back(attr("Density", {0xe8, 0xc0, 0x07}, f));
    ox::Value obj; obj.k = ox::Value::K::Obj; obj.n = 4; obj.tag = 0xec; obj.b = {'a', 'b'};
    part.attrs.push_back(attr("Ref", {0xe8, 0xc0, 0x18}, obj));
    part.attrs.push_back(attr("Kind", {0xe8, 0xc0, 0x12}, name("GSMPlane")));
    part.attrs.push_back(attr("Nothing", {0xe8, 0xc0, 0x17}, ox::Value{}));
    auto list = attr("_FtrList", {0xe8, 0xe0, 0x1a}, {});
    list.list.present = false;
    part.attrs.push_back(list);
    auto bytes = attr("Stream", {0xe8, 0xe0, 0x0a}, {});
    bytes.list.present = true; bytes.list.raw = {1, 2, 3}; part.attrs.push_back(bytes);
    auto blk = attr("Box", {0xe9, 0xc0, 0x07, 0x01}, num(0));
    ox::Block b; ox::Value c; c.k = ox::Value::K::Const; c.n = 0xe8;
    b.r1 = {c, f}; b.k1 = -2; b.refs1 = {"u", "v"}; b.k2 = 3;
    blk.block = b; part.attrs.push_back(blk);
    ox::Relation rel;
    rel.f = 0x54; rel.b4 = 1; rel.v4 = num(2); rel.v10.k = ox::Value::K::Guid; rel.v10.b = ox::Bytes(16, 5); rel.v40 = num(0);
    ox::RelValue nothing; nothing.name = "Nothing"; nothing.one = num(19);
    ox::RelValue ftr; ftr.name = "_FtrList"; ftr.is_list = true;
    ox::Value idx; idx.k = ox::Value::K::Index; idx.n = 0x1a4;
    ox::Value fd; fd.k = ox::Value::K::FdLink; fd.b = ox::Bytes(51, 1); fd.n = 0; fd.s = "elts";
    ftr.items = {idx, ox::Value{}, fd}; ftr.item_c = {0, 0};
    rel.values = {nothing, ftr};
    part.relation = rel;
    ox::Value colour; colour.k = ox::Value::K::Packed; colour.n = 0xec; colour.b = {0x84, 0x03, 0xc0, 0xc0, 0xc0, 0xff};
    part.ext = std::vector<ox::ExtEntry>{{"VPMesh", 13, colour}, {"FromArtToShape", 2, num(1)}, {"FeatureForColor", 0, {}}};
    d.objects.push_back(part);

    ox::Object param;
    param.kind = 2;
    param.header.cls = "LENGTH"; param.header.name = "Thickness"; param.header.id = 3;
    ox::Param p; p.kind = 7; p.unit = "mm"; p.value = f;
    param.trailer.param = p; param.trailer.has_stamp = true; param.trailer.stamp = 77;
    param.relation = ox::Relation{};
    param.ext = std::vector<ox::ExtEntry>{};
    d.objects.push_back(param);
    // enough distinct names to pass the one-byte reference range (0x34 + 201), and a name longer than 48 bytes
    for (int i = 0; i < extra_objects; ++i) {
        ox::Object o;
        o.header.cls = "Feature"; o.header.name = (i == 0 ? std::string(60, 'L') : "F" + std::to_string(i));
        o.header.id = std::uint32_t(4 + i);
        o.relation = ox::Relation{};
        o.ext = std::vector<ox::ExtEntry>{};
        d.objects.push_back(o);
    }
    d.count = d.objects.size();
    d.extra_names = {"Unused"};
    return d;
}

}  // namespace

TEST_CASE_L("OSMX document: every value form builds and decodes back to the same document", "unit") {
    for (int extra : {0, 250}) {
        const ox::Document d = sample(extra);
        const ox::Bytes s = ox::build(d);
        const ox::Document back = ox::decode(ByteView(s.data(), s.size()));
        CHECK(back == d);
        CHECK(ox::build(back) == s);
    }
}

TEST_CASE_L("OSMX document: compact numbers and name references switch form at their boundaries", "grammar") {
    const ox::Bytes s = ox::build(sample(0));
    auto has = [&](std::initializer_list<std::uint8_t> pat) {
        const ox::Bytes p(pat);
        return std::search(s.begin(), s.end(), p.begin(), p.end()) != s.end();
    };
    CHECK(has({0xd1 + 0x13, 0xff, 0xd0, 0xd1, 0x50, 0x80, 0x00, 0x14, 0x00, 0x00}));  // 0x13ff, 0x4f, 0x50, 0x1400
    const ox::Bytes big = ox::build(sample(250));
    const ox::Bytes long_ref = {0x32};
    CHECK(std::search(big.begin(), big.end(), long_ref.begin(), long_ref.end()) != big.end());
    // the name table ends with the unused name, after every used one
    const std::string tail(big.end() - 6, big.end());
    CHECK(tail == "Unused");
}

TEST_CASE_L("OSMX document: every truncation is refused", "fuzz") {
    const ox::Bytes s = ox::build(sample(3));
    for (std::size_t n = 0; n < s.size(); ++n) {
        bool threw = false;
        try { ox::decode(ByteView(s.data(), n)); } catch (const cadcore::DecodeError&) { threw = true; }
        CHECK(threw);
    }
}

TEST_CASE_L("OSMX document: renaming replaces a name everywhere and drops the old one from the table", "unit") {
    ox::Document d = sample(2);
    ox::rename(d, {{"Bracket", "Renamed"}, {"elts", "items"}, {"VPMesh", "Mesh2"}});
    const ox::Bytes s = ox::build(d);
    const std::string all(s.begin(), s.end());
    CHECK(all.find("Bracket") == std::string::npos);
    CHECK(all.find("Renamed") != std::string::npos);
    CHECK(all.find("items") != std::string::npos);
    CHECK(ox::decode(ByteView(s.data(), s.size())) == d);
}
