// Timing helpers of the perf suite (decode and encode share them): minimum-of-repeats timings,
// the growth exponent of time against size, and the two-attempt series rule that keeps a load
// spike on the machine from failing a check without loosening it (both limits still apply to the
// kept series).
#pragma once

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstddef>
#include <vector>

namespace testsupport {

#if defined(__SANITIZE_ADDRESS__)
constexpr bool kSanitized = true;
#elif defined(__has_feature)
#if __has_feature(address_sanitizer)
constexpr bool kSanitized = true;
#else
constexpr bool kSanitized = false;
#endif
#else
constexpr bool kSanitized = false;
#endif

constexpr double kMaxExponent = 1.3;  // linear ~1.0, n log n ~1.05-1.1, quadratic ~2

struct Timing {
    double seconds = 0;
    std::size_t bytes = 0, triangles = 0;  // `bytes` is the size the exponent is fitted against
};

// Minimum wall time of fn() over at least min_reps and at most max_reps runs, stopping early once
// min_reps are done and `budget` seconds have been spent.
template <class F>
double min_seconds(F&& fn, int min_reps = 5, int max_reps = 25, double budget = 0.15) {
    double best = 1e30, total = 0;
    for (int rep = 0; rep < max_reps && (rep < min_reps || total < budget); ++rep) {
        const auto t0 = std::chrono::steady_clock::now();
        fn();
        const double dt = std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count();
        best = std::min(best, dt);
        total += dt;
    }
    return best;
}

// Slope of log(time) against log(size), least squares.
inline double exponent(const std::vector<Timing>& ts) {
    double sx = 0, sy = 0, sxx = 0, sxy = 0;
    const double n = double(ts.size());
    for (const auto& t : ts) {
        const double x = std::log(double(t.bytes)), y = std::log(t.seconds);
        sx += x; sy += y; sxx += x * x; sxy += x * y;
    }
    return (n * sxy - sx * sy) / (n * sxx - sx * sx);
}

struct Series {
    std::vector<Timing> runs;
    double exponent = 0, mbps = 0;  // mbps: size / time at the largest run
    bool passes(double floor_mbps) const { return exponent <= kMaxExponent && (kSanitized || mbps >= floor_mbps); }
};

// Measures `count` sizes (time_one(i) -> Timing, ascending sizes); when the first series misses a
// limit, measures once more and keeps the better exponent.
template <class TimeOne>
Series best_series(std::size_t count, TimeOne&& time_one, double floor_mbps) {
    Series best;
    for (int attempt = 0; attempt < 2; ++attempt) {
        Series s;
        for (std::size_t i = 0; i < count; ++i) s.runs.push_back(time_one(i));
        s.exponent = exponent(s.runs);
        s.mbps = double(s.runs.back().bytes) / 1e6 / s.runs.back().seconds;
        if (attempt == 0 || s.exponent < best.exponent) best = std::move(s);
        if (best.passes(floor_mbps)) break;
    }
    return best;
}

}  // namespace testsupport
