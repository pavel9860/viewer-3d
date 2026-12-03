// Timing helpers of the perf suite (decode and encode share them): minimum-of-repeats timings,
// the growth exponent of time against size, and the two-attempt series rule that keeps a load
// spike on the machine from failing a check without loosening it (both limits still apply to the
// kept series).
#pragma once

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstddef>
#include <ctime>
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

// CPU time of the calling thread: other work on the machine does not count, so cases may run side by side.
inline double thread_cpu_seconds() {
    timespec t{};
    clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t);
    return double(t.tv_sec) + 1e-9 * double(t.tv_nsec);
}

struct Timing {
    double seconds = 0;  // one thread, CPU time: the growth exponent is fitted to it
    double wall = 0;     // wall time with the default threads, when measured (the throughput is then taken from it)
    std::size_t bytes = 0, triangles = 0;  // `bytes` is the size the exponent is fitted against
};

// Minimum of clock() over at least min_reps and at most max_reps runs of fn(), stopping early once min_reps are done and
// `budget` seconds have been spent.
template <class F, class Clock>
double min_seconds(F&& fn, Clock&& clock, int min_reps = 2, int max_reps = 25, double budget = 0.05) {
    double best = 1e30, total = 0;
    for (int rep = 0; rep < max_reps && (rep < min_reps || total < budget); ++rep) {
        const double t0 = clock();
        fn();
        const double dt = clock() - t0;
        best = std::min(best, dt);
        total += dt;
    }
    return best;
}
inline double wall_seconds() { return std::chrono::duration<double>(std::chrono::steady_clock::now().time_since_epoch()).count(); }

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

// Measures `count` sizes (time_one(i) -> Timing, ascending sizes); while a limit is missed, measures again (up to 4 times in
// all) and keeps the smallest time of each size: the minimum converges to the undisturbed time, a real defect stays.
template <class TimeOne>
Series best_series(std::size_t count, TimeOne&& time_one, double floor_mbps) {
    Series s;
    for (int attempt = 0; attempt < 4; ++attempt) {
        for (std::size_t i = 0; i < count; ++i) {
            const Timing t = time_one(i);
            if (attempt == 0) { s.runs.push_back(t); continue; }
            s.runs[i].seconds = std::min(s.runs[i].seconds, t.seconds);
            s.runs[i].wall = std::min(s.runs[i].wall, t.wall);
        }
        s.exponent = exponent(s.runs);
        s.mbps = double(s.runs.back().bytes) / 1e6 / (s.runs.back().wall > 0 ? s.runs.back().wall : s.runs.back().seconds);
        if (s.passes(floor_mbps)) break;
    }
    return s;
}

}  // namespace testsupport
