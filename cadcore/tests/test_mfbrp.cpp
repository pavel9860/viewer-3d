// CATMFBRP codec (encode/catpart/mfbrp): a synthetic naming table (a plane with its edges, a solid with labelled faces
// and a tail record) decodes back to itself, other forms are refused, every truncation is refused. The corpus proof is
// `cadcli osmxrt` (research/cgm/CATPART_DOCUMENT.md).
#include "encode/catpart/mfbrp.hpp"
#include "harness.hpp"

namespace mf = cadcore::enc::catpart::mfbrp;
using cadcore::ByteView;

namespace {

mf::Document sample() {
    mf::Document d;
    mf::Node plane;
    plane.entry = 5; plane.feature = 9; plane.cell = 40; plane.children = {6, 7, 8};
    plane.stamp[0] = 0xf9; plane.stamp[4] = 1;
    mf::Node solid;
    solid.entry = 9; solid.feature = 19; solid.solid = 1; solid.cell = 500; solid.children = {10, 11};
    d.nodes = {plane, solid};
    mf::Leaf face;
    face.entry = 6; face.parent = 5; face.cell = 41;
    d.leaves.push_back(face);
    for (std::uint32_t e : {7u, 8u}) {
        mf::Leaf edge;
        edge.entry = e; edge.parent = 5; edge.label = std::to_string(e - 5); edge.cell = 40 + e;
        d.leaves.push_back(edge);
    }
    for (std::uint32_t e : {10u, 11u}) {
        mf::Leaf f;
        f.entry = e; f.parent = 9; f.label = std::to_string(e - 9); f.solid_face = 1; f.cell = 600 + e;
        if (e == 11) f.keys = {30};
        d.leaves.push_back(f);
    }
    for (std::uint32_t k = 1; k <= 4; ++k) d.tail.push_back({5, k, 700 + k, "0"});
    d.tail.push_back({5, 30, 800, "19"});
    d.keys = {1, 2, 3, 4};
    return d;
}

bool refused(const mf::Bytes& s, std::size_t n) {
    try { mf::decode(ByteView(s.data(), n)); } catch (const cadcore::DecodeError&) { return true; }
    return false;
}

}  // namespace

TEST_CASE_L("CATMFBRP: nodes, labelled leaves and tail records build and decode back", "unit") {
    const mf::Document d = sample();
    const mf::Bytes s = mf::build(d);
    const mf::Document back = mf::decode(ByteView(s.data(), s.size()));
    CHECK(back == d);
    CHECK(mf::build(back) == s);
    CHECK(s[0] == 0x0f && s[1] == 0 && s.size() > 8);
}

TEST_CASE_L("CATMFBRP: other forms and every truncation are refused", "fuzz") {
    mf::Bytes s = mf::build(sample());
    for (std::size_t n = 0; n < s.size(); ++n) CHECK(refused(s, n));
    s[0] = 0x0e;
    CHECK(refused(s, s.size()));
}
