// Prediction pieces shared by the attribute decoder and encoder: the wrap transform (both directions) and the
// parallelogram predictor over a corner table.
#pragma once

#include <algorithm>
#include <cstdint>
#include <vector>

#include "codec/draco/bitstream.hpp"
#include "codec/draco/corner_table.hpp"

namespace cadcore::codec::draco {

// PredictionSchemeWrapTransform: corrections are taken modulo the value range [min, max] so that they stay small.
struct WrapTransform {
    std::int32_t min_value = 0, max_value = 0, max_dif = 0;

    // Throws on an invalid range (decoder input).
    void set(std::int32_t lo, std::int32_t hi) {
        if (lo > hi) bad("wrap transform minimum exceeds maximum");
        const std::int64_t dif = std::int64_t(hi) - lo;
        if (dif >= INT32_MAX) bad("wrap transform range too large");
        min_value = lo;
        max_value = hi;
        max_dif = std::int32_t(1 + dif);
    }
    // The range of `values` (encoder).
    void fit(const std::vector<std::int32_t>& values) {
        if (values.empty()) return set(0, 0);
        const auto [lo, hi] = std::minmax_element(values.begin(), values.end());
        set(*lo, *hi);
    }
    std::int32_t original(std::int32_t pred, std::int32_t corr) const {
        const std::int32_t p = std::clamp(pred, min_value, max_value);
        std::int64_t v = std::int64_t(p) + corr;
        if (v > max_value) v -= max_dif;
        else if (v < min_value) v += max_dif;
        return std::int32_t(v);
    }
    // The correction original() turns back into `value` (value within [min, max]).
    std::int32_t correction(std::int32_t pred, std::int32_t value) const {
        const std::int32_t p = std::clamp(pred, min_value, max_value);
        std::int64_t c = std::int64_t(value) - p;
        const std::int64_t max_corr = max_dif / 2 - ((max_dif & 1) == 0 ? 1 : 0), min_corr = -(max_dif / 2);
        if (c < min_corr) c += max_dif;
        else if (c > max_corr) c -= max_dif;
        return std::int32_t(c);
    }
};

// Parallelogram prediction of entry `entry` at corner `ci` from the face opposite to it: n + p - o of the
// already known entries (all three below `entry`). `values` holds nc components per entry; `v2d` maps
// table vertices to entries. False when the opposite face is missing or not yet known.
template <class T>
bool parallelogram(const T& t, const IVec& v2d, std::int32_t entry, std::int32_t ci, const std::int32_t* values, int nc, std::int32_t* res) {
    const std::int32_t oci = t.Opposite(ci);
    if (oci == kInvalid) return false;
    auto vtod = [&](std::int32_t v) -> std::int32_t {
        if (v < 0 || std::size_t(v) >= v2d.size()) bad("prediction vertex out of range");
        return v2d[std::size_t(v)];
    };
    const std::int32_t vo = vtod(t.Vertex(oci)), vn = vtod(t.Vertex(t.Next(oci))), vp = vtod(t.Vertex(t.Previous(oci)));
    if (vo < 0 || vn < 0 || vp < 0) bad("parallelogram vertex without an entry");
    if (!(vo < entry && vn < entry && vp < entry)) return false;
    for (int c = 0; c < nc; ++c) {
        const std::int64_t r = std::int64_t(values[std::size_t(vn) * std::size_t(nc) + std::size_t(c)]) + values[std::size_t(vp) * std::size_t(nc) + std::size_t(c)] -
                               values[std::size_t(vo) * std::size_t(nc) + std::size_t(c)];
        res[c] = std::int32_t(std::uint32_t(std::uint64_t(r)));
    }
    return true;
}

}  // namespace cadcore::codec::draco
