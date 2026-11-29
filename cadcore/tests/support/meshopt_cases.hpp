// Byte-built meshopt streams (KHR_meshopt_compression, Appendix A/B = EXT_meshopt_compression v0 and
// the v1 attribute format) with the decoded bytes worked out by hand from the format's definitions:
//   attributes  0xa0/0xa1, per block and byte plane a delta group list (v0 modes 0/2/4/8 bits per delta,
//               MSB-first for 2 and 4 bits; the all-ones value of a narrow group escapes to a following
//               byte), zigzag deltas against the previous element, the baseline element and (v1) channel
//               modes in the 32/24-byte tail (the stream is padded to the tail size)
//   triangles   0xe1, one code byte per triangle (edge FIFO, vertex FIFO, new vertex, explicit index
//               delta), codeaux table in the last 16 bytes
//   indices     0xd1, varints (bit 0 chooses one of two running bases, the rest is a zigzag delta), 4 tail bytes
// Every expected value below follows from those rules; none was produced by running the decoder.
#pragma once

#include <cstdint>
#include <string>
#include <vector>

#include "codec/meshopt.hpp"

namespace testsupport {

struct MeshoptCase {
    std::string name;
    std::vector<std::uint8_t> stream;
    std::size_t count, stride;
    cadcore::codec::meshopt::Mode mode;
    cadcore::codec::meshopt::Filter filter;
    std::vector<std::uint8_t> expected;  // empty = the decoder must throw DecodeError
};

inline std::vector<std::uint8_t> bytes(std::initializer_list<std::uint8_t> head, std::size_t zeros = 0, std::initializer_list<std::uint8_t> tail = {}) {
    std::vector<std::uint8_t> v(head);
    v.insert(v.end(), zeros, 0);
    v.insert(v.end(), tail.begin(), tail.end());
    return v;
}

inline const std::vector<MeshoptCase>& meshopt_cases() {
    using cadcore::codec::meshopt::Filter;
    using cadcore::codec::meshopt::Mode;
    auto cat = [](std::vector<std::uint8_t> a, const std::vector<std::uint8_t>& b) {
        a.insert(a.end(), b.begin(), b.end());
        return a;
    };
    // v0 attribute stream of stride 4: 0xa0, plane data, 28 bytes of padding, the 4-byte baseline
    auto v0 = [&](std::vector<std::uint8_t> planes, std::vector<std::uint8_t> baseline) {
        std::vector<std::uint8_t> s = {0xa0};
        s = cat(s, planes);
        s.insert(s.end(), 28, 0);
        return cat(s, baseline);
    };
    // v1 attribute stream of stride 4: 0xa1, control byte and plane data, 19 bytes of padding, baseline + channel mode
    auto v1 = [&](std::vector<std::uint8_t> planes, std::vector<std::uint8_t> baseline, std::uint8_t channel_mode) {
        std::vector<std::uint8_t> s = {0xa1};
        s = cat(s, planes);
        s.insert(s.end(), 19, 0);
        s = cat(s, baseline);
        s.push_back(channel_mode);
        return s;
    };
    const std::vector<std::uint8_t> base = {1, 2, 3, 4};
    const std::vector<std::uint8_t> zeros16(16, 0), tail4 = {0, 0, 0, 0};
    static const std::vector<MeshoptCase> cases = [&] {
        std::vector<MeshoptCase> c;
        auto add = [&](std::string name, std::vector<std::uint8_t> s, std::size_t count, std::size_t stride, Mode m, Filter f, std::vector<std::uint8_t> expected) {
            c.push_back({std::move(name), std::move(s), count, stride, m, f, std::move(expected)});
        };
        const Mode A = Mode::Attributes, T = Mode::Triangles, I = Mode::Indices;
        const Filter N = Filter::None;
        // ---- indices: values 0,1,2,3 = base 0 deltas 0,+1,+1,+1 (zigzag 0,2,2,2; v = zigzag << 1)
        add("indices: ascending run", cat(bytes({0xd1, 0x00, 0x04, 0x04, 0x04}), tail4), 4, 2, I, N, {0, 0, 1, 0, 2, 0, 3, 0});
        // two bases: 5 (base 0, v = 10 << 1), 100 (base 1, v = (200 << 1) | 1 = 401 = 0x91 0x03), 6 (+1: 4), 101 (+1: 5)
        add("indices: two bases and a two-byte varint", cat(bytes({0xd1, 0x14, 0x91, 0x03, 0x04, 0x05}), tail4), 4, 4, I, N,
            {5, 0, 0, 0, 100, 0, 0, 0, 6, 0, 0, 0, 101, 0, 0, 0});
        add("indices: negative delta", cat(bytes({0xd1, 0x28, 0x02}), tail4), 2, 2, I, N, {10, 0, 9, 0});
        add("indices: wrong header", cat(bytes({0xd0, 0x00}), tail4), 1, 2, I, N, {});
        add("indices: stride 3", cat(bytes({0xd1, 0x00}), tail4), 1, 3, I, N, {});
        add("indices: varint without end", cat(bytes({0xd1, 0x80, 0x80, 0x80, 0x80, 0x80}), tail4), 1, 2, I, N, {});
        add("indices: unprocessed bytes before the tail", cat(bytes({0xd1, 0x00, 0x00}), tail4), 1, 2, I, N, {});
        // ---- triangles
        // 0xf0: new triangle, codeaux[0] = 0 -> three new vertices 0 1 2; 0x00: reuse the newest edge (0,2), new vertex 3
        add("triangles: new triangle, then a shared edge with a new vertex", cat(bytes({0xe1, 0xf0, 0x00}), zeros16), 6, 2, T, N, {0, 0, 1, 0, 2, 0, 0, 0, 2, 0, 3, 0});
        // 0x0f: shared edge, vertex = explicit index, zigzag delta 14 -> +7
        add("triangles: explicit index", cat(bytes({0xe1, 0xf0, 0x0f, 0x0e}), zeros16), 6, 4, T, N, {0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 7, 0, 0, 0});
        // 0x0d: last - 1 (last = 7) -> 6 on the edge (0,7) pushed by the previous triangle
        add("triangles: previous explicit index minus one", cat(bytes({0xe1, 0xf0, 0x0f, 0x0d, 0x0e}), zeros16), 9, 2, T, N,
            {0, 0, 1, 0, 2, 0, 0, 0, 2, 0, 7, 0, 0, 0, 7, 0, 6, 0});
        // 0x01: vertex FIFO entry 1 (vertices pushed 0 1 2: entry 0 is 2, entry 1 is 1)
        add("triangles: vertex FIFO reference", cat(bytes({0xe1, 0xf0, 0x01}), zeros16), 6, 2, T, N, {0, 0, 1, 0, 2, 0, 0, 0, 2, 0, 1, 0});
        // 0xfe: new triangle with an explicit z/w byte (0: all three vertices new, next restarts at 0)
        add("triangles: explicit z/w byte", cat(bytes({0xe1, 0xfe, 0x00}), zeros16), 3, 2, T, N, {0, 0, 1, 0, 2, 0});
        add("triangles: edge FIFO read before any edge", cat(bytes({0xe1, 0x00}), zeros16), 3, 2, T, N, {});
        add("triangles: count not a multiple of 3", cat(bytes({0xe1, 0xf0}), zeros16), 2, 2, T, N, {});
        add("triangles: wrong header", cat(bytes({0xe0, 0xf0}), zeros16), 3, 2, T, N, {});
        add("triangles: too short", bytes({0xe1, 0xf0, 0x00}), 3, 2, T, N, {});
        add("triangles: stride 1", cat(bytes({0xe1, 0xf0}), zeros16), 3, 1, T, N, {});
        add("triangles: unprocessed data bytes", cat(bytes({0xe1, 0xf0, 0x55}), zeros16), 3, 2, T, N, {});
        // ---- attributes v0 (stride 4, two elements; planes: one 2-bit header byte per plane, then group data)
        add("attributes v0: zero deltas repeat the baseline", v0(bytes({0, 0, 0, 0}), base), 2, 4, A, N, {1, 2, 3, 4, 1, 2, 3, 4});
        // mode 1 = 2-bit deltas, MSB-first: element 0 = 2 (zigzag +1), element 1 = 1 (zigzag -1)
        add("attributes v0: 2-bit deltas", v0(bytes({0x01, 0x90, 0, 0, 0, 0, 0, 0}), base), 2, 4, A, N, {2, 2, 3, 4, 1, 2, 3, 4});
        // 2-bit value 3 escapes: element 1's delta is the byte 0x08 after the packed bytes (zigzag +4)
        add("attributes v0: 2-bit escape", v0(bytes({0x01, 0xb0, 0, 0, 0, 0x08, 0, 0, 0}), base), 2, 4, A, N, {2, 2, 3, 4, 6, 2, 3, 4});
        // mode 3 = 8-bit deltas, 16 raw bytes: +2 (4), -2 (3)
        add("attributes v0: 8-bit deltas", v0(cat(bytes({0x03, 0x04, 0x03}), bytes({}, 14 + 3)), base), 2, 4, A, N, {3, 2, 3, 4, 1, 2, 3, 4});
        // mode 2 = 4-bit deltas, high nibble first: 6 (+3), 5 (-3)
        add("attributes v0: 4-bit deltas", v0(bytes({0x02, 0x65}, 7 + 3), base), 2, 4, A, N, {4, 2, 3, 4, 1, 2, 3, 4});
        // two groups (17 elements): a plane header byte holds the modes of up to four groups
        {
            std::vector<std::uint8_t> planes = {0x0c};  // group 0: mode 0 (no data), group 1: mode 3 (8-bit)
            planes.insert(planes.end(), {0x02});        // group 1 element 0 (index 16): +1
            planes.insert(planes.end(), 15, 0);
            planes.insert(planes.end(), {0, 0, 0});      // headers of planes 1..3
            std::vector<std::uint8_t> expect;
            for (int i = 0; i < 17; ++i) expect.insert(expect.end(), {std::uint8_t(i < 16 ? 1 : 2), 2, 3, 4});
            add("attributes v0: two groups with different modes", v0(planes, base), 17, 4, A, N, expect);
        }
        add("attributes v0: wrong header byte", cat(bytes({0xa2}), cat(bytes({0, 0, 0, 0}, 28), base)), 2, 4, A, N, {});
        add("attributes v0: stride not a multiple of 4", v0(bytes({0, 0, 0, 0}), base), 2, 6, A, N, {});
        add("attributes v0: truncated group data", cat(bytes({0xa0, 0x03, 0x04}), bytes({}, 0, {})), 2, 4, A, N, {});
        add("attributes v0: bytes left before the tail", v0(bytes({0, 0, 0, 0, 0xee}), base), 2, 4, A, N, {});
        // ---- attributes v1: control byte (2 bits per plane: 0 = delta groups of 1/2/4 bits, 2 = zero, 3 = literal)
        add("attributes v1: zero planes", v1(bytes({0xaa}), base, 0), 2, 4, A, N, {1, 2, 3, 4, 1, 2, 3, 4});
        // plane 0 control 0, group mode 1 = 1-bit values (LSB-first): the all-ones value 1 escapes, so both
        // elements read a following byte: 2 (+1) and 1 (-1)
        add("attributes v1: 1-bit group with escapes", v1(bytes({0xa8, 0x01, 0x03, 0x00, 0x02, 0x01}), base, 0), 2, 4, A, N, {2, 2, 3, 4, 1, 2, 3, 4});
        // literal planes: one delta byte per element; plane 0 = 2, 1 (+1, -1)
        add("attributes v1: literal planes", v1(bytes({0xff, 0x02, 0x01, 0, 0, 0, 0, 0, 0}), base, 0), 2, 4, A, N, {2, 2, 3, 4, 1, 2, 3, 4});
        // channel mode 1: 16-bit lanes; plane 0 delta 4 (+2) on 0x0201 -> 0x0203
        add("attributes v1: 16-bit channel mode", v1(bytes({0xff, 0x04, 0x00, 0, 0, 0, 0, 0, 0}), base, 1), 2, 4, A, N, {3, 2, 3, 4, 3, 2, 3, 4});
        // channel mode 2: xor of the 32-bit word with the delta word rotated left by 32 - rot
        add("attributes v1: xor channel mode", v1(bytes({0xff, 0xf0, 0x00, 0, 0, 0, 0, 0, 0}), base, 2), 2, 4, A, N, {0xf1, 2, 3, 4, 0xf1, 2, 3, 4});
        add("attributes v1: xor channel mode with rotation 8", v1(bytes({0xff, 0xf0, 0x00, 0, 0, 0, 0, 0, 0}), base, 0x82), 2, 4, A, N, {1, 2, 3, 0xf4, 1, 2, 3, 0xf4});
        add("attributes v1: invalid channel mode", v1(bytes({0xaa}), base, 3), 2, 4, A, N, {});
        // ---- filters on one decoded element (zero deltas: the element is the baseline)
        add("filter octahedral (8-bit): +z", v0(bytes({0, 0, 0, 0}), bytes({0, 0, 127, 9})), 1, 4, A, Filter::Octahedral, {0, 0, 127, 9});
        add("filter octahedral (8-bit): +x", v0(bytes({0, 0, 0, 0}), bytes({127, 0, 127, 9})), 1, 4, A, Filter::Octahedral, {127, 0, 0, 9});
        add("filter exponential: 3 * 2^-1", v0(bytes({0, 0, 0, 0}), bytes({3, 0, 0, 0xff})), 1, 4, A, Filter::Exponential, {0, 0, 0xc0, 0x3f});
        add("filter colour (8-bit): YCoCg", v0(bytes({0, 0, 0, 0}), bytes({100, 10, 0, 255})), 1, 4, A, Filter::Color, {110, 100, 90, 255});
        {
            std::vector<std::uint8_t> s = {0xa0};
            s.insert(s.end(), 8, 0);   // 8 planes of zero deltas
            s.insert(s.end(), 24, 0);  // padding to the 32-byte tail
            s = cat(s, bytes({0, 0, 0, 0, 0, 0, 3, 0}));
            add("filter quaternion: identity (w index 3)", s, 1, 8, A, Filter::Quaternion, {0, 0, 0, 0, 0, 0, 0xff, 0x7f});
        }
        add("filter on a triangle stream", cat(bytes({0xe1, 0xf0}), zeros16), 3, 2, T, Filter::Exponential, {});
        {
            std::vector<std::uint8_t> s = {0xa0};
            s.insert(s.end(), 12 + 20 + 12, 0);  // 12 planes, padding to the 32-byte tail, a 12-byte baseline
            add("filter octahedral: stride 12", s, 1, 12, A, Filter::Octahedral, {});
        }
        return c;
    }();
    return cases;
}

}  // namespace testsupport
