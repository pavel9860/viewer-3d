#include "formats/catia/data.hpp"

#include <algorithm>
#include <cstring>

#include "cadcore/error.hpp"
#include "formats/catia/store.hpp"

namespace cadcore::formats::catia {
namespace {

[[noreturn]] void bad(const std::string& what, std::size_t at) { fail(ErrorCode::Malformed, "CATIA Data stream: " + what, at); }


// NUL-terminated string at `at` within `b`, or the rest of `b`.
std::string cstr(ByteView b, std::size_t& at) {
    std::size_t e = at;
    while (e < b.size && b[e] != 0) ++e;
    std::string s(reinterpret_cast<const char*>(b.data + at), e - at);
    at = e + 1;
    return s;
}

// Offsets of the live sections, in stream order, from the "Indexe" stream (positions are 1-based 8-byte words):
//   entry: u16 words, u16 bf, 16 bytes, u32 section, u32 next, u32 previous (a ring of siblings), u16 n, 6 bytes, u32 child[n] (low 24 bits)
// The entries form a tree from word 1. Sections and entries that the tree does not reach are free space left by earlier saves.
// In all 2,131 indexed files of the corpus whose sections adjoin, the tree reaches exactly those sections.
std::vector<std::size_t> live_sections(const std::vector<std::uint8_t>& index, bool big) {
    const std::uint8_t* p = index.data();
    const std::size_t words = index.size() / 8;
    std::vector<bool> seen(words + 1, false);
    std::vector<std::uint32_t> todo{1};
    std::vector<std::size_t> out;
    while (!todo.empty()) {
        const std::uint32_t w = todo.back();
        todo.pop_back();
        if (w == 0 || w > words) bad("index entry outside the index", 8 * std::size_t(w));
        if (seen[w]) continue;
        seen[w] = true;
        const std::size_t at = 8 * (std::size_t(w) - 1);
        if (at + 40 > index.size() || load_u16(p + at + 2, big) != 0xbf) bad("index entry header", at);
        const std::size_t n = load_u16(p + at + 32, big), end = at + 8 * std::size_t(load_u16(p + at, big));
        if (end > index.size() || at + 40 + 4 * n > end) bad("index entry past its end", at);
        const std::uint32_t section = load_u32(p + at + 20, big);
        if (section == 0) bad("index entry without a section", at);
        out.push_back(8 * (std::size_t(section) - 1));
        todo.push_back(load_u32(p + at + 24, big));
        todo.push_back(load_u32(p + at + 28, big));
        for (std::size_t k = 0; k < n; ++k) todo.push_back(load_u32(p + at + 40 + 4 * k, big) & 0xffffff);
    }
    std::sort(out.begin(), out.end());
    return out;
}

}  // namespace

std::optional<DataStream> read_data_stream(ByteView file) {
    if (file.size < 8 || std::memcmp(file.data, "V5_CFV", 6) != 0) return std::nullopt;
    const Store store = read_store(file);
    const StreamInfo* info = store.find("Data");
    if (!info) return std::nullopt;
    DataStream out;
    out.bytes = std::make_shared<const std::vector<std::uint8_t>>(read_stream(file, store, *info));
    const std::uint8_t* d = out.bytes->data();
    const std::size_t n = out.bytes->size();
    if (n == 0) return out;
    if (n < 16) bad("shorter than a section header", 0);
    out.big = d[8] == 0 && d[9] == 1;
    const bool big = out.big;
    std::vector<std::size_t> live;
    const StreamInfo* index = store.find("Indexe");
    if (index) live = live_sections(read_stream(file, store, *index), big);
    for (std::size_t a = index ? live.front() : 0, next = 0; a < n;) {
        if (a + 16 > n) bad("section header past the stream end", a);
        const std::uint64_t end = a + 8 * std::uint64_t(load_u32(d + a + 4, big));
        if (end < a + 16 || end > n) bad("section length out of range", a);
        if (load_u16(d + a + 8, big) != 1) bad("section without its container header", a + 8);
        DataSection s;
        s.offset = a;
        s.kind = load_u16(d + a + 10, big);
        s.index = load_u32(d + a + 12, big);
        for (std::size_t q = a + 16; q < end;) {
            if (q + 8 > end) bad("item header past its section", q);
            const std::uint64_t len = 8 * std::uint64_t(load_u32(d + q + 4, big));
            if (len < 8 || q + len > end) bad("item length out of range", q);
            DataItem it{load_u16(d + q, big), q + 8, ByteView(d + q + 8, std::size_t(len - 8))};
            if (it.tag == 2 && s.cls.empty()) {
                std::size_t k = 0;
                s.cls = cstr(it.body, k);
                if (k < it.body.size) s.super = cstr(it.body, k);
            }
            s.items.push_back(it);
            q += std::size_t(len);
        }
        out.sections.push_back(std::move(s));
        if (!index) {
            a = std::size_t(end);
            continue;
        }
        if (++next == live.size()) break;
        if (live[next] < end || live[next] >= n) bad("index sections overlap or lie past the stream end", live[next]);
        a = live[next];
    }
    return out;
}

bool is_part_document(ByteView file) {
    try {
        if (const auto d = read_data_stream(file))
            for (const DataSection& s : d->sections)
                if (s.cls == "CATPrtCont") return true;
    } catch (const DecodeError&) {
    }
    return false;
}

}  // namespace cadcore::formats::catia
