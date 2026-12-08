// DEFLATE encoder and zip writer: every output inflates / reads back to its input, the output does not depend on the thread
// count, the codes written are complete, the lengths are optimal and limited, and the sizes are what the block types promise.
#include <algorithm>
#include <cstring>
#include <queue>
#include <random>
#include <string>

#include "cadcore/encode.hpp"
#include "codec/deflate.hpp"
#include "codec/inflate.hpp"
#include "formats/zip.hpp"
#include "formats/zip_writer.hpp"
#include "harness.hpp"

using namespace cadcore;
using Bytes = std::vector<std::uint8_t>;

namespace {

Bytes text_like(std::size_t n, unsigned seed) {
    std::mt19937 rng(seed);
    const char* words[] = {"<vertex x=\"", "<triangle v1=\"", "\" y=\"", "0.125", "-3.5e2", "\"/>\n", "12", "7"};
    std::string s;
    while (s.size() < n) s += words[rng() % 8];
    s.resize(n);
    return Bytes(s.begin(), s.end());
}

Bytes noise(std::size_t n, unsigned seed) {
    std::mt19937 rng(seed);
    Bytes b(n);
    for (auto& x : b) x = std::uint8_t(rng());
    return b;
}

Bytes unpack(const Bytes& packed, std::size_t size) {
    const Buffer out = codec::inflate(ByteView(packed.data(), packed.size()), size, size);
    return Bytes(out.begin(), out.end());
}

// LSB-first bit reader for the header check below.
struct Bits {
    const Bytes& b;
    std::size_t at = 0;
    std::uint32_t take(int n) {
        std::uint32_t v = 0;
        for (int i = 0; i < n; ++i, ++at) v |= std::uint32_t((b[at / 8] >> (at % 8)) & 1) << i;
        return v;
    }
};

// Decodes a code of the given lengths one bit at a time (canonical codes, 3.2.2: the symbols of one length are in order
// and their codes follow each other); returns the symbol.
int read_symbol(Bits& in, const std::vector<int>& len) {
    std::vector<int> count(16, 0);
    for (int l : len) ++count[std::size_t(l)];
    count[0] = 0;
    std::uint32_t code = 0, first = 0;
    int index = 0;
    for (int l = 1; l <= 15; ++l) {
        code |= in.take(1);
        const int c = count[std::size_t(l)];
        if (int(code) - c < int(first)) {
            int rank = int(code - first);
            for (std::size_t s = 0; s < len.size(); ++s)
                if (len[s] == l && rank-- == 0) return int(s);
        }
        index += c;
        first = (first + std::uint32_t(c)) << 1;
        code <<= 1;
    }
    return -1;
}

template <class F> bool throws(F&& f) {
    try { f(); } catch (const std::exception&) { return true; }
    return false;
}

// Kraft sum of the lengths in units of 2^-15: 32768 exactly for a complete code.
long kraft(const std::vector<int>& len) {
    long k = 0;
    for (int l : len)
        if (l) k += 1L << (15 - l);
    return k;
}

// Reads the header of the first (dynamic) block of a stream and returns the Kraft sums of its three codes.
struct HeaderCodes {
    long lit, dist, code_length;
    int hlit, hdist;
};
HeaderCodes dynamic_header(const Bytes& packed) {
    Bits in{packed};
    REQUIRE(in.take(1) <= 1);
    REQUIRE(in.take(2) == 2);
    const int hlit = int(in.take(5)) + 257, hdist = int(in.take(5)) + 1, hclen = int(in.take(4)) + 4;
    static const int order[19] = {16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15};
    std::vector<int> cl(19, 0);
    for (int i = 0; i < hclen; ++i) cl[std::size_t(order[i])] = int(in.take(3));
    std::vector<int> lens;
    // the two alphabets are run-length coded separately: a run never crosses from one to the other
    std::vector<int> lit, dist;
    for (int part = 0; part < 2; ++part) {
        std::vector<int>& dst = part ? dist : lit;
        const int want = part ? hdist : hlit;
        while (int(dst.size()) < want) {
            const int s = read_symbol(in, cl);
            REQUIRE(s >= 0);
            if (s < 16) dst.push_back(s);
            else if (s == 16) { REQUIRE(!dst.empty()); const int p = dst.back(); for (int r = int(in.take(2)) + 3; r > 0; --r) dst.push_back(p); }
            else if (s == 17) for (int r = int(in.take(3)) + 3; r > 0; --r) dst.push_back(0);
            else for (int r = int(in.take(7)) + 11; r > 0; --r) dst.push_back(0);
        }
        REQUIRE(int(dst.size()) == want);   // no run overshoots the alphabet
    }
    return {kraft(lit), kraft(dist), kraft(cl), hlit, hdist};
}

}  // namespace

TEST_CASE("deflate: every level and block type inflates to the input, for sizes around every boundary") {
    const std::size_t sizes[] = {0, 1, 2, 3, 4, 258, 259, 4096, 65534, 65535, 65536, 65537, 131071, 200000};
    int streams = 0;
    for (std::size_t n : sizes) {
        const Bytes inputs[] = {text_like(n, unsigned(n)), noise(n, unsigned(n) + 1), Bytes(n, 0), Bytes(n, 0xAB)};
        for (const Bytes& in : inputs)
            for (int level : {0, 1, 3, 4, 6, 9})
                for (codec::BlockKind kind : {codec::BlockKind::Auto, codec::BlockKind::Stored, codec::BlockKind::Fixed, codec::BlockKind::Dynamic}) {
                    CAPTURE(n);
                    CAPTURE(level);
                    CAPTURE(int(kind));
                    const Bytes packed = codec::deflate(in.data(), in.size(), {.level = level, .blocks = kind});
                    ++streams;
                    if (unpack(packed, in.size()) != in) { CHECK(false); return; }
                }
    }
    CHECK(streams == 14 * 4 * 6 * 4);
}

TEST_CASE("deflate: matches overlap their own output, reach the maximum length and the maximum distance") {
    Bytes in;
    for (int i = 0; i < 40000; ++i) in.push_back(std::uint8_t("abc"[i % 3]));   // distance 3, length 258
    const Bytes far = noise(32768, 5);                                           // a copy exactly 32768 back
    in.insert(in.end(), far.begin(), far.end());
    in.insert(in.end(), far.begin(), far.end());
    for (int level : {1, 6, 9}) {
        const Bytes packed = codec::deflate(in.data(), in.size(), {.level = level});
        CHECK(unpack(packed, in.size()) == in);
        CHECK(packed.size() < 32768 + 2000);   // the second copy of the noise (a distance of 32768) and the run cost almost nothing
    }
}

TEST_CASE("deflate: segments of 1 MiB are joined into one stream; a match reaches back into the previous segment") {
    const std::size_t seg = codec::kDeflateSegment;
    for (std::size_t n : {seg - 1, seg, seg + 1, 2 * seg + 5}) {
        const Bytes in = text_like(n, 3);
        const Bytes packed = codec::deflate(in.data(), in.size(), {.level = 6});
        CAPTURE(n);
        CHECK(unpack(packed, in.size()) == in);
    }
    // the last 20000 bytes of segment 0 come again at the start of segment 1: with the window carried over they are matches
    Bytes in = noise(2 * seg, 11);
    std::copy(in.begin() + std::ptrdiff_t(seg - 20000), in.begin() + std::ptrdiff_t(seg), in.begin() + std::ptrdiff_t(seg));
    const Bytes packed = codec::deflate(in.data(), in.size(), {.level = 6});
    CHECK(unpack(packed, in.size()) == in);
    CHECK(packed.size() < 2 * seg - 20000 + 4000);
}

TEST_CASE("deflate: the output does not depend on the thread count") {
    const Bytes in = text_like(5 * codec::kDeflateSegment / 2 + 17, 21);
    const Bytes one = codec::deflate(in.data(), in.size(), {.level = 6, .threads = 1});
    for (unsigned t : {2u, 3u, 6u, 0u}) {
        CAPTURE(t);
        CHECK(codec::deflate(in.data(), in.size(), {.level = 6, .threads = t}) == one);
    }
    CHECK(codec::deflate(in.data(), in.size(), {.level = 6, .threads = 1}) == one);   // and a second run
    CHECK(unpack(one, in.size()) == in);
    // inflate_parallel reads the segments (a sync block marks each boundary) as the sequential decoder does
    const Buffer par = codec::inflate_parallel(ByteView(one.data(), one.size()), in.size(), in.size(), 6);
    CHECK(Bytes(par.begin(), par.end()) == in);
}

TEST_CASE("deflate: ratio and the size bound of incompressible data") {
    const Bytes text = text_like(1 << 20, 4);
    const Bytes l1 = codec::deflate(text.data(), text.size(), {.level = 1}), l6 = codec::deflate(text.data(), text.size(), {.level = 6}),
                l9 = codec::deflate(text.data(), text.size(), {.level = 9});
    CHECK(l6.size() < text.size() / 3);
    CHECK(l9.size() <= l6.size() + 16);
    CHECK(l6.size() <= l1.size());
    const Bytes rnd = noise(300000, 8);
    for (int level : {1, 6, 9}) {
        const Bytes packed = codec::deflate(rnd.data(), rnd.size(), {.level = level});
        CHECK(packed.size() <= rnd.size() + 5 * (rnd.size() / 32768 + 1));   // stored blocks: 5 bytes of header per block of at most 32768 tokens
    }
    CHECK(codec::deflate(rnd.data(), rnd.size(), {.level = 0}).size() == rnd.size() + 5 * 5);   // 5 stored blocks
}

TEST_CASE("deflate: the codes written are complete (a code of one or no symbol is padded to two)") {
    const Bytes inputs[] = {text_like(50000, 1), Bytes(1000, 'x'), Bytes{'a', 'b', 'c', 'd', 'e', 'f', 'g'}, Bytes(300, 7)};
    for (const Bytes& in : inputs) {
        const Bytes packed = codec::deflate(in.data(), in.size(), {.level = 6, .blocks = codec::BlockKind::Dynamic});
        const HeaderCodes h = dynamic_header(packed);
        CHECK(h.lit == 32768);
        CHECK(h.dist == 32768);
        CHECK(h.code_length == 32768);
        CHECK(unpack(packed, in.size()) == in);
    }
}

TEST_CASE("huffman_code_lengths: optimal when the limit does not bind, complete and limited when it does") {
    std::mt19937 rng(9);
    for (int round = 0; round < 200; ++round) {
        const int n = 2 + int(rng() % 15);   // at most 16 symbols: depth at most 15, the limit never binds
        std::vector<std::uint32_t> f(static_cast<std::size_t>(n));
        for (auto& x : f) x = rng() % 5 == 0 ? 0u : 1 + rng() % 1000;
        if (std::count_if(f.begin(), f.end(), [](std::uint32_t x) { return x != 0; }) < 2) f[0] = f[1] = 1;
        std::vector<std::uint8_t> len(static_cast<std::size_t>(n));
        codec::huffman_code_lengths(f.data(), n, 15, len.data());
        // reference: the cost of Huffman's algorithm
        std::priority_queue<std::uint64_t, std::vector<std::uint64_t>, std::greater<>> q;
        for (auto x : f) if (x) q.push(x);
        std::uint64_t cost = 0;
        while (q.size() > 1) {
            const std::uint64_t a = q.top(); q.pop();
            const std::uint64_t b = q.top(); q.pop();
            cost += a + b;
            q.push(a + b);
        }
        std::uint64_t got = 0;
        long k = 0;
        for (int i = 0; i < n; ++i) {
            CHECK((f[std::size_t(i)] != 0) == (len[std::size_t(i)] != 0));
            got += std::uint64_t(f[std::size_t(i)]) * len[std::size_t(i)];
            if (len[std::size_t(i)]) k += 1L << (15 - len[std::size_t(i)]);
        }
        CHECK(got == cost);
        CHECK(k == 32768);
    }
    // Fibonacci frequencies need a code 39 deep unconstrained; limited to 15 the code is still complete
    for (int limit : {15, 7}) {
        std::vector<std::uint32_t> f;
        std::uint32_t a = 1, b = 1;
        for (int i = 0; i < (limit == 15 ? 40 : 19); ++i) { f.push_back(a); const std::uint32_t c = a + b; a = b; b = c; }
        std::vector<std::uint8_t> len(f.size());
        codec::huffman_code_lengths(f.data(), int(f.size()), limit, len.data());
        long k = 0;
        int longest = 0;
        for (std::uint8_t l : len) { longest = std::max<int>(longest, l); k += 1L << (15 - l); }
        CAPTURE(limit);
        CHECK(longest <= limit);
        CHECK(longest == limit);   // the limit binds
        CHECK(k == 32768);
    }
    std::uint32_t one[3] = {0, 5, 0};
    std::uint8_t len[3];
    codec::huffman_code_lengths(one, 3, 15, len);
    CHECK((len[0] == 0 && len[1] == 1 && len[2] == 0));
}

TEST_CASE("deflate: a stream of a frequency distribution that needs the length limit inflates") {
    // symbol i appears about fib(i) times, with no repeated 3-byte strings (every window is distinct), so the literal code is skewed
    std::vector<std::uint32_t> count;
    std::uint32_t a = 1, b = 1;
    for (int i = 0; i < 26; ++i) { count.push_back(a); const std::uint32_t c = a + b; a = b; b = c; }
    Bytes in;
    std::mt19937 rng(2);
    for (std::size_t s = 0; s < count.size(); ++s)
        for (std::uint32_t k = 0; k < count[s] / 4 + 1; ++k) in.push_back(std::uint8_t(s * 9 + 1));
    std::shuffle(in.begin(), in.end(), rng);
    for (int level : {1, 9}) {
        const Bytes packed = codec::deflate(in.data(), in.size(), {.level = level, .blocks = codec::BlockKind::Dynamic});
        CHECK(unpack(packed, in.size()) == in);
        const HeaderCodes h = dynamic_header(packed);
        CHECK(h.lit == 32768);
    }
}

TEST_CASE("zip writer: entries read back through the reader, methods as asked, fixed time stamps, repeatable") {
    const Bytes a = text_like(100000, 1), b = noise(5000, 2), empty;
    const std::vector<formats::ZipFile> files = {{"dir/a.xml", ByteView(a.data(), a.size()), formats::ZipMethod::Smallest},
                                                 {"b.bin", ByteView(b.data(), b.size()), formats::ZipMethod::Smallest},
                                                 {"forced.xml", ByteView(a.data(), a.size()), formats::ZipMethod::Stored},
                                                 {"forced noise", ByteView(b.data(), b.size()), formats::ZipMethod::Deflate},
                                                 {"empty", ByteView(empty.data(), 0), formats::ZipMethod::Smallest},
                                                 {"\xC3\xA4.txt", ByteView(a.data(), 10), formats::ZipMethod::Smallest}};
    const Bytes zip = formats::write_zip(files);
    CHECK(formats::write_zip(files, {.level = 6, .threads = 6}) == zip);
    formats::ZipArchive arc(ByteView(zip.data(), zip.size()));
    CHECK(arc.names().size() == files.size());
    for (const formats::ZipFile& f : files) {
        const auto got = arc.read(f.name);
        CAPTURE(f.name);
        REQUIRE(got.has_value());
        CHECK(Bytes(got->begin(), got->end()) == Bytes(f.data.data, f.data.data + f.data.size));
    }
    // walk the central directory: method, flags, time, date, attributes
    std::size_t eocd = zip.size() - 22;
    REQUIRE(load_le<std::uint32_t>(&zip[eocd]) == 0x06054b50);
    CHECK(load_le<std::uint16_t>(&zip[eocd + 10]) == files.size());
    std::size_t at = load_le<std::uint32_t>(&zip[eocd + 16]);
    const std::uint16_t want_method[] = {8, 0, 0, 8, 0, 0};
    for (std::size_t i = 0; i < files.size(); ++i) {
        REQUIRE(load_le<std::uint32_t>(&zip[at]) == 0x02014b50);
        CAPTURE(i);
        CHECK(load_le<std::uint16_t>(&zip[at + 10]) == want_method[i]);
        CHECK(load_le<std::uint16_t>(&zip[at + 12]) == 0);        // time 00:00:00
        CHECK(load_le<std::uint16_t>(&zip[at + 14]) == 0x0021);   // date 1980-01-01
        CHECK(load_le<std::uint16_t>(&zip[at + 8]) == (i == 5 ? 0x0800 : 0));   // UTF-8 names are flagged
        CHECK(load_le<std::uint32_t>(&zip[at + 38]) == 0);        // external attributes
        at += 46 + files[i].name.size();
    }
    CHECK(at == eocd);
    // a corrupted CRC is caught by the reader (the writer stored the real one)
    Bytes bad = zip;
    const std::size_t inside_first = 30 + std::string("dir/a.xml").size() + 20;   // inside the first entry's data
    REQUIRE(inside_first < bad.size());
    bad[inside_first] ^= 1;
    formats::ZipArchive broken(ByteView(bad.data(), bad.size()));
    CHECK(throws([&] { broken.read("dir/a.xml"); }));
}

TEST_CASE("zip writer: names are checked") {
    const Bytes d(3, 1);
    CHECK(throws([&] { formats::write_zip({{"", ByteView(d.data(), d.size()), formats::ZipMethod::Stored}}); }));
    CHECK(throws([&] { formats::write_zip({{std::string("a\0b", 3), ByteView(d.data(), d.size()), formats::ZipMethod::Stored}}); }));
    CHECK(throws([&] { formats::write_zip({{std::string(70000, 'x'), ByteView(d.data(), d.size()), formats::ZipMethod::Stored}}); }));
    CHECK_NOTHROW(formats::write_zip({}));
}
