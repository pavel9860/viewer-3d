#include "codec/draco/writer.hpp"

#include <algorithm>
#include <numeric>

#include "codec/draco/constants.hpp"

namespace cadcore::codec::draco {
namespace {

// Final state of an rANS / rABS coder, written after its data with a 2-bit length prefix in the top bits of the
// last byte (the inverse of read_init).
void flush_state(std::vector<std::uint8_t>& buf, std::uint32_t state) {
    int n;
    std::uint32_t v;
    if (state < (1u << 6)) { n = 1; v = state; }
    else if (state < (1u << 14)) { n = 2; v = (1u << 14) | state; }
    else if (state < (1u << 22)) { n = 3; v = (2u << 22) | state; }
    else { n = 4; v = (3u << 30) | state; }
    for (int i = 0; i < n; ++i) buf.push_back(std::uint8_t(v >> (8 * i)));
}

// rANS coder over an alphabet 0..num_symbols-1 ("RAnsSymbolEncoder"): probabilities scaled to the precision of the
// given alphabet bit length, every used symbol at least 1.
class SymbolEncoder {
public:
    SymbolEncoder(int unique_symbols_bit_length, const std::vector<std::uint64_t>& counts) {
        precision_ = 1u << rans_precision_bits(unique_symbols_bit_length);
        l_base_ = precision_ * 4;
        const std::uint64_t total = std::accumulate(counts.begin(), counts.end(), std::uint64_t(0));
        prob_.assign(counts.size(), 0);
        std::int64_t sum = 0;
        for (std::size_t i = 0; i < counts.size(); ++i) {
            if (counts[i] == 0) continue;
            const std::uint64_t p = (counts[i] * precision_ + total / 2) / total;
            prob_[i] = std::uint32_t(std::max<std::uint64_t>(p, 1));
            sum += prob_[i];
        }
        // Make the probabilities sum to the precision: excess is taken from the largest, a deficit goes to the largest.
        std::vector<std::size_t> order(counts.size());
        std::iota(order.begin(), order.end(), std::size_t(0));
        std::stable_sort(order.begin(), order.end(), [&](std::size_t a, std::size_t b) { return prob_[a] > prob_[b]; });
        std::int64_t diff = std::int64_t(precision_) - sum;
        if (diff > 0) prob_[order[0]] += std::uint32_t(diff);
        for (std::size_t k = 0; diff < 0 && k < order.size(); ++k) {
            const std::int64_t take = std::min<std::int64_t>(-diff, std::int64_t(prob_[order[k]]) - 1);
            prob_[order[k]] -= std::uint32_t(take);
            diff += take;
        }
        cum_.resize(prob_.size());
        std::uint32_t c = 0;
        for (std::size_t i = 0; i < prob_.size(); ++i) { cum_[i] = c; c += prob_[i]; }
    }

    // Symbol count, then per symbol a byte with a 2-bit token (extra bytes, or 3 = a run of zero probabilities).
    void write_table(Writer& w) const {
        const std::size_t n = prob_.size();
        w.varint(n);
        for (std::size_t i = 0; i < n; ++i) {
            const std::uint32_t p = prob_[i];
            if (p == 0) {
                std::uint32_t offset = 0;
                while (offset < (1u << 6) - 1 && i + offset + 1 < n && prob_[i + offset + 1] == 0) ++offset;
                w.u8(offset << 2 | 3);
                i += offset;
                continue;
            }
            const int extra = p >= (1u << 14) ? 2 : p >= (1u << 6) ? 1 : 0;
            w.u8(((p << 2) | std::uint32_t(extra)) & 0xff);
            for (int b = 0; b < extra; ++b) w.u8((p >> (8 * (b + 1) - 2)) & 0xff);
        }
    }

    // The symbols, coded last to first so that the decoder reads them first to last; then the size and the data.
    void write_data(Writer& w, const std::uint32_t* syms, std::size_t n) const {
        std::vector<std::uint8_t> buf;
        std::uint32_t state = l_base_;
        for (std::size_t i = n; i-- > 0;) {
            const std::uint32_t p = prob_[syms[i]];
            while (state >= (l_base_ / precision_) * kIoBase * p) {
                buf.push_back(std::uint8_t(state % kIoBase));
                state /= kIoBase;
            }
            state = (state / p) * precision_ + state % p + cum_[syms[i]];
        }
        flush_state(buf, state - l_base_);
        w.varint(buf.size());
        w.bytes(buf);
    }

private:
    std::uint32_t precision_ = 0, l_base_ = 0;
    std::vector<std::uint32_t> prob_, cum_;
};

int bit_length(std::uint32_t v) { return most_significant_bit(v) + 1; }

}  // namespace

void BitEncoder::finish(Writer& w) const {
    std::uint64_t zeros = 0;
    for (bool b : bits_) zeros += !b;
    const std::uint64_t total = std::max<std::size_t>(bits_.size(), 1);
    const std::uint32_t p0 = std::uint32_t(std::clamp<std::uint64_t>((zeros * kP8Precision + total / 2) / total, 1, kP8Precision - 1));
    const std::uint32_t p1 = kP8Precision - p0;
    std::vector<std::uint8_t> buf;
    std::uint32_t state = kAnsLBase;
    for (std::size_t i = bits_.size(); i-- > 0;) {
        const bool val = bits_[i];
        const std::uint32_t ls = val ? p1 : p0;
        while (state >= (kAnsLBase / kP8Precision) * kIoBase * ls) {
            buf.push_back(std::uint8_t(state % kIoBase));
            state /= kIoBase;
        }
        state = (state / ls) * kP8Precision + state % ls + (val ? 0 : p1);
    }
    flush_state(buf, state - kAnsLBase);
    w.u8(p0);
    w.varint(buf.size());
    w.bytes(buf);
}

void encode_symbols(Writer& w, const std::uint32_t* values, std::size_t num_values, int num_components) {
    if (num_values == 0) return;
    const std::uint32_t max_value = *std::max_element(values, values + num_values);
    const int max_bits = bit_length(max_value);
    if (max_bits <= kMaxRawSymbolBitLength) {
        const int bits = std::max(max_bits, 1);
        std::vector<std::uint64_t> counts(std::size_t(max_value) + 1, 0);
        for (std::size_t i = 0; i < num_values; ++i) ++counts[values[i]];
        w.u8(RAW_SYMBOLS);
        w.u8(std::uint32_t(bits));
        const SymbolEncoder coder(bits, counts);
        coder.write_table(w);
        coder.write_data(w, values, num_values);
        return;
    }
    // Tagged: per tuple the bit length of its largest component (rANS), then the components in that many bits.
    const std::size_t nc = std::size_t(num_components);
    std::vector<std::uint32_t> tags;
    tags.reserve(num_values / nc + 1);
    for (std::size_t i = 0; i < num_values; i += nc) {
        std::uint32_t m = 0;
        for (std::size_t j = i; j < std::min(num_values, i + nc); ++j) m = std::max(m, values[j]);
        tags.push_back(std::uint32_t(bit_length(m)));
    }
    std::vector<std::uint64_t> counts(std::size_t(*std::max_element(tags.begin(), tags.end())) + 1, 0);
    for (std::uint32_t t : tags) ++counts[t];
    w.u8(TAGGED_SYMBOLS);
    const SymbolEncoder coder(kTagBitLength, counts);
    coder.write_table(w);
    coder.write_data(w, tags.data(), tags.size());
    BitWriter bits;
    for (std::size_t i = 0, k = 0; i < num_values; i += nc, ++k)
        for (std::size_t j = i; j < std::min(num_values, i + nc); ++j) bits.bits(values[j], int(tags[k]));
    w.bytes(bits.bytes());
}

}  // namespace cadcore::codec::draco
