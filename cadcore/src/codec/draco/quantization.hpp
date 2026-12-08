// Attribute quantization (AttributeQuantizationTransform): value = q * (range / (2^bits - 1)) + min per component,
// in float arithmetic as the decoder computes it; and the parameters the encoder chooses.
#pragma once

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <limits>
#include <vector>

namespace cadcore::codec::draco {

// Bits the encoder gives positions and normals (octahedral coordinates) in its quantized variants.
constexpr int kPositionQuantizationBits = 16;
constexpr int kNormalQuantizationBits = 12;

inline std::int32_t max_quantized(int bits) { return std::int32_t((1u << std::uint32_t(bits)) - 1); }
inline float quantization_delta(float range, int bits) { return range / float(max_quantized(bits)); }
inline float dequantize(std::int32_t q, float delta, float min) { return float(q) * delta + min; }

// The quantization the encoder writes for a set of finite float tuples (nc components each): per-component minimum
// and one range for all components. The range is max_quantized(bits) * 2^k with the smallest k that covers the
// values, so delta is the power of two 2^k exactly: quantizing dequantized values again gives the same values.
struct Quantization {
    std::vector<float> min;
    float range = 0;
    int bits = 0;

    static Quantization fit(const float* values, std::size_t count, int nc, int bits) {
        Quantization q;
        q.bits = bits;
        q.min.assign(std::size_t(nc), 0.0f);
        if (count == 0) return q;
        std::vector<float> max(static_cast<std::size_t>(nc));
        for (int c = 0; c < nc; ++c) q.min[std::size_t(c)] = max[std::size_t(c)] = values[c];
        for (std::size_t i = 1; i < count; ++i)
            for (int c = 0; c < nc; ++c) {
                const float v = values[i * std::size_t(nc) + std::size_t(c)];
                if (v < q.min[std::size_t(c)]) q.min[std::size_t(c)] = v;
                if (v > max[std::size_t(c)]) max[std::size_t(c)] = v;
            }
        double extent = 0;
        for (int c = 0; c < nc; ++c) extent = std::max(extent, double(max[std::size_t(c)]) - double(q.min[std::size_t(c)]));
        if (extent > 0) {
            const double mq = max_quantized(bits);
            int k = std::numeric_limits<float>::min_exponent - 1;  // smallest normal power of two
            while (std::ldexp(mq, k) < extent) ++k;
            q.range = float(std::ldexp(mq, k));
        }
        return q;
    }
    float delta() const { return quantization_delta(range, bits); }
    std::int32_t quantize(float v, int c) const {
        if (range == 0) return 0;
        const double r = std::floor((double(v) - double(min[std::size_t(c)])) / double(delta()) + 0.5);
        return std::int32_t(std::min(std::max(r, 0.0), double(max_quantized(bits))));
    }
    float value(std::int32_t q, int c) const { return dequantize(q, delta(), min[std::size_t(c)]); }
};

}  // namespace cadcore::codec::draco
