// Octahedral normal coordinates (OctahedronToolBox): the quantised (s, t) form of unit vectors used by the
// normal attribute decoder and its octahedron prediction transforms, both directions.
#pragma once

#include <cmath>
#include <cstdint>
#include <cstdlib>

#include "codec/draco/bitstream.hpp"
#include "codec/draco/constants.hpp"

namespace cadcore::codec::draco {

struct Octahedron {
    std::int32_t bits = 0, max_quantized = 0, max_value = 0, center = 0;
    float dequant_scale = 0;

    void set_bits(std::int32_t q) {
        if (q < 2 || q > 30) bad("normal quantization bits out of range");
        bits = q;
        max_quantized = std::int32_t((1u << q) - 1);
        max_value = max_quantized - 1;
        dequant_scale = 2.f / float(max_value);
        center = max_value / 2;
    }
    void set_max_quantized(std::int32_t mq) {
        if (mq % 2 == 0) bad("even maximum quantized normal value");
        set_bits(most_significant_bit(std::uint32_t(mq)) + 1);
    }
    bool in_diamond(std::int32_t s, std::int32_t t) const { return std::uint32_t(std::abs(s)) + std::uint32_t(std::abs(t)) <= std::uint32_t(center); }
    void invert_diamond(std::int32_t& s, std::int32_t& t) const {
        std::int32_t ss, st;
        if (s >= 0 && t >= 0) { ss = 1; st = 1; }
        else if (s <= 0 && t <= 0) { ss = -1; st = -1; }
        else { ss = s > 0 ? 1 : -1; st = t > 0 ? 1 : -1; }
        const std::uint32_t cs = std::uint32_t(ss * center), ct = std::uint32_t(st * center);
        std::uint32_t us = std::uint32_t(s), ut = std::uint32_t(t);
        us = us + us - cs;
        ut = ut + ut - ct;
        if (ss * st >= 0) { const std::uint32_t tmp = us; us = 0u - ut; ut = 0u - tmp; }
        else std::swap(us, ut);
        us += cs;
        ut += ct;
        s = std::int32_t(us) / 2;
        t = std::int32_t(ut) / 2;
    }
    std::int32_t mod_max(std::int32_t x) const {
        if (x > center) return x - max_quantized;
        if (x < -center) return x + max_quantized;
        return x;
    }
    void canonicalize_coords(std::int32_t& s, std::int32_t& t) const {
        if ((s == 0 && t == 0) || (s == 0 && t == max_value) || (s == max_value && t == 0)) { s = max_value; t = max_value; }
        else if (s == 0 && t > center) t = center - (t - center);
        else if (s == max_value && t < center) t = center + (center - t);
        else if (t == max_value && s < center) s = center + (center - s);
        else if (t == 0 && s > center) s = center - (s - center);
    }
    void vector_to_coords(const std::int32_t* v, std::int32_t& s, std::int32_t& t) const {
        if (v[0] >= 0) {
            s = v[1] + center;
            t = v[2] + center;
        } else {
            s = v[1] < 0 ? std::abs(v[2]) : max_value - std::abs(v[2]);
            t = v[2] < 0 ? std::abs(v[1]) : max_value - std::abs(v[1]);
        }
        canonicalize_coords(s, t);
    }
    void canonicalize_vector(std::int32_t* v) const {
        const std::int64_t abs_sum = std::int64_t(std::abs(std::int64_t(v[0]))) + std::abs(std::int64_t(v[1])) + std::abs(std::int64_t(v[2]));
        if (abs_sum == 0) {
            v[0] = center;
        } else {
            v[0] = std::int32_t(std::int64_t(v[0]) * center / abs_sum);
            v[1] = std::int32_t(std::int64_t(v[1]) * center / abs_sum);
            const std::int32_t r = center - std::abs(v[0]) - std::abs(v[1]);
            v[2] = v[2] >= 0 ? r : -r;
        }
    }
    void to_unit_vector(std::int32_t qs, std::int32_t qt, float* out) const {
        float y = float(qs) * dequant_scale - 1.f, z = float(qt) * dequant_scale - 1.f;
        const float x = 1.f - std::abs(y) - std::abs(z);
        float x_offset = -x;
        x_offset = x_offset < 0 ? 0 : x_offset;
        y += y < 0 ? x_offset : -x_offset;
        z += z < 0 ? x_offset : -x_offset;
        const float n2 = x * x + y * y + z * z;
        if (n2 < 1e-6f) {
            out[0] = out[1] = out[2] = 0;
        } else {
            const float d = 1.0f / std::sqrt(n2);
            out[0] = x * d;
            out[1] = y * d;
            out[2] = z * d;
        }
    }

    // The coordinates of a float vector (any length; zero and non-finite vectors become +x), as the encoder writes them:
    // Draco's integer rounding onto the octahedron, then the neighbouring grid point (in canonical coordinates) whose
    // decoded unit vector (to_unit_vector) is closest to the normalised input. A vector that is the decoding of a grid
    // point therefore gets that grid point back: quantising decoded normals again changes nothing.
    void from_vector(const float* v, std::int32_t& s, std::int32_t& t) const {
        double x = v[0], y = v[1], z = v[2];
        const double abs_sum = std::fabs(x) + std::fabs(y) + std::fabs(z);
        if (!(abs_sum > 1e-6) || !std::isfinite(abs_sum)) { x = 1; y = 0; z = 0; }
        else { x /= abs_sum; y /= abs_sum; z /= abs_sum; }
        std::int32_t iv[3];
        iv[0] = std::int32_t(std::floor(x * center + 0.5));
        iv[1] = std::int32_t(std::floor(y * center + 0.5));
        iv[2] = center - std::abs(iv[0]) - std::abs(iv[1]);
        if (iv[2] < 0) {
            if (iv[1] > 0) iv[1] += iv[2];
            else iv[1] -= iv[2];
            iv[2] = 0;
        }
        if (z < 0) iv[2] = -iv[2];
        vector_to_coords(iv, s, t);
        const double len = std::sqrt(x * x + y * y + z * z);
        const double want[3] = {x / len, y / len, z / len};
        auto error = [&](std::int32_t a, std::int32_t b) {
            float u[3];
            to_unit_vector(a, b, u);
            double e = 0;
            for (int k = 0; k < 3; ++k) e += (double(u[k]) - want[k]) * (double(u[k]) - want[k]);
            return e;
        };
        double best = error(s, t);
        const std::int32_t s0 = s, t0 = t;
        for (std::int32_t ds = -1; ds <= 1; ++ds)
            for (std::int32_t dt = -1; dt <= 1; ++dt) {
                std::int32_t a = s0 + ds, b = t0 + dt;
                if (a < 0 || b < 0 || a > max_value || b > max_value) continue;
                canonicalize_coords(a, b);
                const double e = error(a, b);
                if (e < best) { best = e; s = a; t = b; }
            }
    }
};

}  // namespace cadcore::codec::draco
