#include "core/text.hpp"

#include <algorithm>
#include <cstring>

#include "core/parallel.hpp"

#if defined(__SSE2__)
#include <emmintrin.h>
#endif

namespace cadcore::text {

std::string_view as_utf8(std::string_view raw, std::string& storage) {
    auto b = [&](std::size_t i) { return static_cast<unsigned char>(raw[i]); };
    if (raw.size() >= 3 && b(0) == 0xEF && b(1) == 0xBB && b(2) == 0xBF) return raw.substr(3);
    if (raw.size() < 2) return raw;
    const bool le = b(0) == 0xFF && b(1) == 0xFE, be = b(0) == 0xFE && b(1) == 0xFF;
    if (!le && !be) return raw;
    storage.clear();
    storage.reserve(raw.size() / 2);
    auto unit = [&](std::size_t i) { return le ? char16_t(b(i) | b(i + 1) << 8) : char16_t(b(i) << 8 | b(i + 1)); };
    for (std::size_t i = 2; i + 1 < raw.size(); i += 2) {
        std::uint32_t cp = unit(i);
        if (cp >= 0xD800 && cp < 0xDC00 && i + 3 < raw.size()) {
            const std::uint32_t lo = unit(i + 2);
            if (lo >= 0xDC00 && lo < 0xE000) { cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00); i += 2; }
        }
        if (cp < 0x80) storage += char(cp);
        else if (cp < 0x800) { storage += char(0xC0 | cp >> 6); storage += char(0x80 | (cp & 63)); }
        else if (cp < 0x10000) { storage += char(0xE0 | cp >> 12); storage += char(0x80 | (cp >> 6 & 63)); storage += char(0x80 | (cp & 63)); }
        else { storage += char(0xF0 | cp >> 18); storage += char(0x80 | (cp >> 12 & 63)); storage += char(0x80 | (cp >> 6 & 63)); storage += char(0x80 | (cp & 63)); }
    }
    return storage;
}

namespace {

// Newlines in [p, e).
std::size_t count_newlines(const char* p, const char* e) {
    std::size_t n = 0;
#if defined(__SSE2__)
    const __m128i nl = _mm_set1_epi8('\n');
    while (e - p >= 16) {
        // up to 255 groups of 16 bytes summed per byte lane, then added up
        __m128i acc = _mm_setzero_si128();
        const std::size_t groups = std::min<std::size_t>(255, std::size_t(e - p) / 16);
        for (std::size_t i = 0; i < groups; ++i, p += 16)
            acc = _mm_sub_epi8(acc, _mm_cmpeq_epi8(_mm_loadu_si128(reinterpret_cast<const __m128i*>(p)), nl));
        const __m128i sums = _mm_sad_epu8(acc, _mm_setzero_si128());
        n += std::size_t(_mm_cvtsi128_si32(sums)) + std::size_t(_mm_cvtsi128_si32(_mm_unpackhi_epi64(sums, sums)));
    }
#endif
    for (; p < e; ++p) n += *p == '\n';
    return n;
}

}  // namespace

LineIndex::LineIndex(std::string_view t, std::size_t from, unsigned threads) : t_(t), from_(from) {
    const std::size_t blocks = (t.size() - from + kBlock - 1) / kBlock;
    counts_.assign(blocks, 0);
    parallel_for(blocks, 16, threads, [&](std::size_t b0, std::size_t e0) {
        for (std::size_t k = b0; k < e0; ++k) {
            const std::size_t a = from + k * kBlock;
            counts_[k] = std::uint32_t(count_newlines(t.data() + a, t.data() + std::min(t.size(), a + kBlock)));
        }
    });
}

bool LineIndex::line_start(std::size_t pos) const { return pos == from_ || (pos > from_ && pos < t_.size() && t_[pos - 1] == '\n'); }

std::size_t LineIndex::lines_from(std::size_t pos) const {
    // the line at pos, and one more after every newline before the last byte
    std::size_t k = (pos - from_) / kBlock;
    const std::size_t block_end = std::min(t_.size(), from_ + (k + 1) * kBlock);
    std::size_t n = count_newlines(t_.data() + std::min(pos, block_end), t_.data() + block_end);
    for (++k; k < counts_.size(); ++k) n += counts_[k];
    if (pos < t_.size() && t_.back() == '\n') --n;
    return n + 1;
}

std::size_t LineIndex::line_after(std::size_t pos, std::size_t r) const {
    if (r == 0) return pos;
    std::size_t k = (pos - from_) / kBlock;
    const char* p = t_.data() + pos;
    const char* end = t_.data() + std::min(t_.size(), from_ + (k + 1) * kBlock);
    while (true) {
        const std::size_t here = p < end ? count_newlines(p, end) : 0;
        if (here >= r)  // the r-th newline from p is in [p, end)
            for (;; ++p) {
                p = static_cast<const char*>(std::memchr(p, '\n', std::size_t(end - p)));
                if (--r == 0) return std::size_t(p + 1 - t_.data());
            }
        r -= here;
        for (++k; k < counts_.size() && counts_[k] < r; ++k) r -= counts_[k];
        if (k >= counts_.size()) return t_.size();
        p = t_.data() + from_ + k * kBlock;
        end = t_.data() + std::min(t_.size(), from_ + (k + 1) * kBlock);
    }
}

std::size_t parallel_line_records(const LineIndex& lines, std::size_t pos, std::size_t count, unsigned threads, std::size_t& parts,
                                  const std::function<std::size_t(std::size_t, std::size_t, std::size_t, std::size_t)>& parse) {
    parts = count < 8192 ? 1 : thread_count(threads);
    if (parts < 2) return std::string_view::npos;
    if (!lines.line_start(pos) || count > lines.lines_from(pos)) return std::string_view::npos;
    std::vector<std::size_t> at(parts + 1);  // the line of record count * k / parts
    at[0] = pos;
    for (std::size_t k = 1; k <= parts; ++k) at[k] = lines.line_after(at[k - 1], count * k / parts - count * (k - 1) / parts);
    std::vector<Slot<bool>> ok(parts);
    std::vector<std::function<void()>> tasks;
    for (std::size_t k = 0; k < parts; ++k)
        tasks.push_back([&, k] {
            const std::size_t a = count * k / parts, b = count * (k + 1) / parts;
            try {
                ok[k].value = parse(k, at[k], a, b - a) == at[k + 1];
            } catch (const DecodeError&) {
                ok[k].value = false;  // the sequential parse decides
            }
        });
    run_all(tasks, threads);
    for (auto& o : ok)
        if (!o.value) return std::string_view::npos;
    return at[parts];
}

}  // namespace cadcore::text
