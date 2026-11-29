// meshopt decoders (KHR_meshopt_compression) against byte-built streams with hand-derived results
// (support/meshopt_cases.hpp), and JSON \u escapes (the glTF JSON layer shares them).
#include <string>

#include "cadcore/error.hpp"
#include "codec/json.hpp"
#include "codec/meshopt.hpp"
#include "harness.hpp"
#include "support/meshopt_cases.hpp"

using namespace cadcore;

TEST_CASE("meshopt: byte-built attribute, triangle and index streams decode to their hand-derived values") {
    for (const testsupport::MeshoptCase& c : testsupport::meshopt_cases()) {
        CAPTURE(c.name);
        const ByteView v(c.stream.data(), c.stream.size());
        if (c.expected.empty()) {
            bool threw = false;
            try {
                (void)codec::meshopt::decode(v, c.count, c.stride, c.mode, c.filter);
            } catch (const DecodeError&) {
                threw = true;
            }
            CHECK(threw);
        } else {
            std::vector<std::uint8_t> out;
            REQUIRE_NOTHROW(out = codec::meshopt::decode(v, c.count, c.stride, c.mode, c.filter));
            CHECK(out == c.expected);
        }
    }
}

TEST_CASE("meshopt: every truncation of a valid stream decodes or raises DecodeError") {
    for (const testsupport::MeshoptCase& c : testsupport::meshopt_cases()) {
        if (c.expected.empty()) continue;
        CAPTURE(c.name);
        for (std::size_t n = 0; n < c.stream.size(); ++n) {
            try {
                (void)codec::meshopt::decode(ByteView(c.stream.data(), n), c.count, c.stride, c.mode, c.filter);
            } catch (const DecodeError&) {
            }
        }
    }
    CHECK(true);
}

TEST_CASE("json: \\u escapes decode to UTF-8, surrogate pairs combine, bad escapes are rejected") {
    struct Row { const char* text; std::string utf8; };
    const Row ok[] = {
        {R"("\u0041")", "A"},
        {R"("\u00e9")", "\xc3\xa9"},
        {R"("\u00E9")", "\xc3\xa9"},
        {R"("\u20ac")", "\xe2\x82\xac"},
        {R"("\ud83d\ude00")", "\xf0\x9f\x98\x80"},
        {R"("a\u0000b")", std::string("a\0b", 3)},
    };
    for (const Row& r : ok) {
        CAPTURE(r.text);
        json::Value v;
        REQUIRE_NOTHROW(v = json::parse(r.text));
        CHECK(v.is(json::Type::String));
        CHECK(v.string == r.utf8);
    }
    for (const char* bad : {R"("\u12G4")", R"("\u12")", R"("\u")", R"("\uzzzz")", R"("\x41")"}) {
        CAPTURE(bad);
        bool threw = false;
        try {
            (void)json::parse(bad);
        } catch (const DecodeError&) {
            threw = true;
        }
        CHECK(threw);
    }
}
