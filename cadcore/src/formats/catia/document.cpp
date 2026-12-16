#include "formats/catia/document.hpp"

#include <algorithm>
#include <cstring>

#include "cadcore/catia.hpp"
#include "cadcore/error.hpp"

namespace cadcore::formats::catia {
std::optional<Uuid> document_uuid(ByteView f) {
    // The table is written in the byte order of the writer's platform (big-endian on UNIX
    // workstations); the GUID itself is a byte string in both.
    constexpr std::size_t kScan = 2u << 20;  // the table sits near the start of the file
    const std::size_t limit = f.size < kScan ? f.size : kScan;
    std::optional<Uuid> found;
    int count = 0;
    for (const bool big : {false, true}) {
        const std::string_view marker = big ? std::string_view("\x00\x02\x20\x81", 4) : std::string_view("\x02\x00\x81\x20", 4);
        const std::string_view tail_marker = big ? std::string_view("\x00\x03\x00\xf7\x00\x00\x00\x03", 8) : std::string_view("\x03\x00\xf7\x00\x03\x00\x00\x00", 8);
        for (std::size_t a = f.find(marker, 32, limit); a != ByteView::npos; a = f.find(marker, a + 1, limit)) {
            const std::size_t s = a - 32;
            if (s + 40 > f.size) continue;
            if (load_u16(f.data + s + 16, big) != 1 || load_u16(f.data + s + 18, big) != 0x6c || load_u32(f.data + s + 20, big) != 2 || load_u32(f.data + s + 28, big) != 0) continue;
            const std::uint32_t f10 = load_u32(f.data + s + 36, big);
            const std::size_t names = s + 40;
            const std::size_t z1 = f.find(std::string_view("\0", 1), names, f.size);
            if (z1 == ByteView::npos) continue;
            const std::size_t z2 = f.find(std::string_view("\0", 1), z1 + 1, f.size);
            if (z2 == ByteView::npos) continue;
            const std::size_t n1 = z1 - names, n2 = z2 - z1 - 1;
            if (f10 != (n1 + n2 + 2 + 7) / 8 + 1) continue;
            const std::size_t tail = names + 8 * (std::size_t(f10) - 1);
            if (tail + 24 > f.size || std::memcmp(f.data + tail, tail_marker.data(), 8) != 0) continue;
            bool padded = true;
            for (std::size_t i = z2 + 1; i < tail; ++i) padded = padded && f[i] == 0;
            if (!padded) continue;
            if (n1 == 11 && std::memcmp(f.data + names, "CATProdCont", 11) == 0) {
                Uuid u;
                std::memcpy(u.data(), f.data + tail + 8, 16);
                found = u;
                ++count;
            }
        }
    }
    if (count != 1) return std::nullopt;
    return found;
}

std::optional<Uuid> root_storage_id(ByteView f) {
    if (f.size < 32 || std::memcmp(f.data, "V5_CFV2", 7) != 0) return std::nullopt;
    const std::size_t off = load_be<std::uint32_t>(f.data + 8), len = load_be<std::uint32_t>(f.data + 12);
    if (off > f.size || len > f.size - off) return std::nullopt;
    const std::uint8_t* c = f.data + off;
    auto hexv = [](std::uint8_t hi, std::uint8_t lo, std::uint8_t& out) {
        auto d = [](std::uint8_t ch) { return ch >= '0' && ch <= '9' ? ch - '0' : ch >= 'a' && ch <= 'f' ? ch - 'a' + 10 : -1; };
        if (d(hi) < 0 || d(lo) < 0) return false;
        out = std::uint8_t(d(hi) * 16 + d(lo));
        return true;
    };
    std::optional<Uuid> found;
    int count = 0;
    constexpr std::size_t kNeed = 4 + 64;  // u32be name length 68 (its last byte reads 'D'), UTF-16BE '.', then 32 x (00 hex)
    for (std::size_t i = 0; i + kNeed <= len; ++i) {
        if (c[i] != 0 || c[i + 1] != 'D' || c[i + 2] != 0 || c[i + 3] != '.') continue;  // 00 44 | 00 2e
        Uuid u;
        bool ok = true;
        for (std::size_t k = 0; k < 16 && ok; ++k) {
            const std::uint8_t* h = c + i + 4 + k * 4;
            ok = h[0] == 0 && h[2] == 0 && hexv(h[1], h[3], u[k]);
        }
        if (ok) { found = u; ++count; }
    }
    return count == 1 ? found : std::nullopt;
}

std::map<std::uint64_t, std::string> match_shape_links(const std::set<std::uint64_t>& links, const Uuid& self, const std::vector<ShapeCgr>& cgrs, std::string& why) {
    std::map<std::uint64_t, std::string> out;
    if (links.empty()) return out;
    std::vector<std::pair<unsigned, std::string>> mine;
    for (const ShapeCgr& c : cgrs)
        if (std::equal(c.id.begin(), c.id.begin() + 8, self.begin())) mine.emplace_back(unsigned(c.id[12]) | unsigned(c.id[13]) << 8, c.path);
    std::sort(mine.begin(), mine.end());
    bool consecutive = *links.rbegin() - *links.begin() + 1 == links.size();
    for (std::size_t i = 1; i < mine.size(); ++i) consecutive = consecutive && mine[i].first == mine[i - 1].first + 1;
    if (mine.empty()) why = "no CGR file of the same session found";
    else if (mine.size() != links.size() || !consecutive)
        why = std::to_string(links.size()) + " shape link(s) but " + std::to_string(mine.size()) + " CGR file(s) of the same session, not consecutive or not as many: not matched";
    else {
        std::size_t k = 0;
        for (const std::uint64_t a : links) out.emplace(a, mine[k++].second);
    }
    return out;
}

Uuid link_target(ByteView blob, std::size_t at) {
    if (blob.size < 18 || blob[0] != 0x11 || blob[1] != 0x03) fail(ErrorCode::Malformed, "CATIA document link with an unknown layout", at);
    Uuid u;
    std::memcpy(u.data(), blob.data + 2, 16);
    return u;
}

}  // namespace cadcore::formats::catia

namespace cadcore {

std::optional<std::string> catia_document_id(ByteView file) {
    const auto u = formats::catia::document_uuid(file);
    if (!u) return std::nullopt;
    static const char* k = "0123456789abcdef";
    std::string s;
    for (auto b : *u) { s += k[b >> 4]; s += k[b & 15]; }
    return s;
}

}  // namespace cadcore
