// Minimal self-contained test harness (no third-party code).
//
//   TEST_CASE("name") { ... }         registers a test
//   TEST_CASE_L("name", "a,b") { ... } the same with explicit comma-separated labels
//   CHECK(expr)                       records a failure and continues
//   REQUIRE(expr)                     records a failure and ends the test case
//   CHECK_NOTHROW(expr), REQUIRE_NOTHROW(expr)
//   CAPTURE(value)                    adds "name := value" to failure reports in the current scope
//   SKIP("reason")                    ends the case as skipped (corpus files absent); counted as a
//                                     failure when CADCORE_REQUIRE_SAMPLES=1 / --require-samples
//
// Labels (unit, grammar, corpus, fuzz, perf) select what runs: explicit labels, else "corpus" for a
// case that names the corpus, else a default per source file (default_labels below).
#pragma once

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <exception>
#include <functional>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

namespace harness {

struct Case {
    const char* name;
    void (*fn)();
    const char* file;
    const char* labels;  // explicit comma-separated labels, or null for the defaults
};

inline std::vector<Case>& registry() {
    static std::vector<Case> r;
    return r;
}
// Capture context of the running case (cases run on several threads: thread-local).
inline std::vector<std::function<std::string()>>& context() {
    thread_local std::vector<std::function<std::string()>> c;
    return c;
}
struct Stats {
    std::atomic<long> assertions{0}, failures{0};
};
inline long& case_failures() {  // failures of the case running on this thread
    thread_local long n = 0;
    return n;
}
inline long& case_assertions() {  // assertions of the case running on this thread
    thread_local long n = 0;
    return n;
}
inline std::mutex& output() {
    static std::mutex m;
    return m;
}
inline Stats& stats() {
    static Stats s;
    return s;
}
inline void count_assertion() {
    ++stats().assertions;
    ++case_assertions();
}
inline bool& require_samples() {
    static bool b = [] {
        const char* e = std::getenv("CADCORE_REQUIRE_SAMPLES");
        return e && std::string(e) != "0";
    }();
    return b;
}
struct RequireFailed {};
struct Skipped {
    std::string reason;
};

inline void report(const char* file, int line, const char* expr, const char* what, const char* threw = nullptr) {
    ++stats().failures;
    ++case_failures();
    const std::lock_guard<std::mutex> lock(output());
    std::fprintf(stderr, "%s:%d: FAILED %s( %s )\n", file, line, what, expr);
    if (threw) std::fprintf(stderr, "    threw: %s\n", threw);
    for (auto& c : context()) std::fprintf(stderr, "    with %s\n", c().c_str());
}

struct Registrar {
    Registrar(const char* name, void (*fn)(), const char* file, const char* labels = nullptr) { registry().push_back({name, fn, file, labels}); }
};

struct Capture {
    template <class T>
    Capture(const char* name, const T& value) {
        context().push_back([name, &value] {
            std::ostringstream o;
            o << name << " := " << value;
            return o.str();
        });
    }
    ~Capture() { context().pop_back(); }
};

// --- labels ----------------------------------------------------------------------------------------
inline bool contains(const std::string& s, const char* part) { return s.find(part) != std::string::npos; }

// Labels of a case: explicit; else by source file, "corpus" when the case needs the sample files.
inline std::string default_labels(const Case& c) {
    if (c.labels) return c.labels;
    std::string file = c.file ? c.file : "";
    file = file.substr(file.find_last_of("/\\") + 1);  // basename (__FILE__ is the full path)
    const std::string name = c.name;
    std::string l;
    auto add = [&](const char* x) { l += (l.empty() ? "" : ",") + std::string(x); };
    if (contains(file, "perf")) add("perf");
    else if (contains(file, "test_robustness")) add("fuzz");
    else if (contains(file, "test_cgm") || contains(file, "test_catia_grammar")) add(contains(name, "corpus") ? "corpus" : "grammar");
    else if (contains(file, "test_cgr") || contains(file, "test_catproduct") || contains(file, "test_threedxml") || contains(file, "test_draco") ||
             contains(name, "large real"))
        add("corpus");
    else add("unit");
    if (!contains(file, "test_robustness") && !contains(file, "perf") && (contains(name, "truncated") || contains(name, "corrupted"))) add("fuzz");
    return l;
}
inline bool has_label(const std::string& labels, const std::string& want) {
    for (std::size_t b = 0; b <= labels.size();) {
        std::size_t e = labels.find(',', b);
        if (e == std::string::npos) e = labels.size();
        if (labels.compare(b, e - b, want) == 0) return true;
        b = e + 1;
    }
    return false;
}

// --- running ---------------------------------------------------------------------------------------
struct Options {
    std::string filter;         // substring of the case name
    std::vector<std::string> exclude;  // not cases whose name contains one of these
    std::string label;          // only cases with this label
    std::string exclude_label;  // not cases with this label
    bool list = false, times = false;
    double timeout = 120;  // seconds per case
    int jobs = 4;
};

struct Result {
    const Case* c = nullptr;
    double seconds = 0;
    long assertions = 0;
    bool failed = false, skipped = false;
    std::string reason;
};

// Watchdog slot of one worker: a case that runs longer than the limit ends the process (a hung
// decoder cannot be interrupted from outside), naming the case.
struct Slot {
    std::atomic<long long> start_ns{0};  // 0 = idle
    std::atomic<const char*> name{nullptr};
};
inline long long now_ns() {
    return std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now().time_since_epoch()).count();
}

// Runs the selected cases on `jobs` threads (default 4, CADCORE_TEST_JOBS; cases must not share
// mutable state). Cases slower than 0.5 s are listed; --times lists every case.
inline int run_all(const Options& opt) {
    std::vector<const Case*> cases;
    for (const Case& c : registry()) {
        const std::string labels = default_labels(c);
        if (!opt.filter.empty() && std::string(c.name).find(opt.filter) == std::string::npos) continue;
        if (std::any_of(opt.exclude.begin(), opt.exclude.end(), [&](const std::string& x) { return std::string(c.name).find(x) != std::string::npos; })) continue;
        if (!opt.label.empty() && !has_label(labels, opt.label)) continue;
        if (!opt.exclude_label.empty() && has_label(labels, opt.exclude_label)) continue;
        cases.push_back(&c);
    }
    if (opt.list) {
        for (const Case* c : cases) std::printf("%-14s %s\n", default_labels(*c).c_str(), c->name);
        return 0;
    }
    std::vector<Result> results(cases.size());
    std::atomic<std::size_t> next{0};
    std::atomic<int> failed_cases{0}, skipped_cases{0};
    const int jobs = std::max(1, opt.jobs);
    std::vector<Slot> slots{std::size_t(jobs)};
    std::atomic<bool> done{false};
    std::thread watchdog([&] {
        while (!done) {
            std::this_thread::sleep_for(std::chrono::milliseconds(50));
            for (Slot& s : slots) {
                const long long t0 = s.start_ns;
                if (t0 && double(now_ns() - t0) * 1e-9 > opt.timeout) {
                    std::fprintf(stderr, "TIMEOUT: test case '%s' ran longer than %.0f s\n", s.name.load(), opt.timeout);
                    std::fflush(stderr);
                    std::_Exit(3);
                }
            }
        }
    });
    auto worker = [&](Slot& slot) {
        for (std::size_t i; (i = next++) < cases.size();) {
            const Case& c = *cases[i];
            Result& r = results[i];
            r.c = &c;
            case_failures() = 0;
            case_assertions() = 0;
            slot.name = c.name;
            const long long t0 = now_ns();
            slot.start_ns = t0;
            try {
                c.fn();
            } catch (const RequireFailed&) {
            } catch (const Skipped& s) {
                r.skipped = true;
                r.reason = s.reason;
            } catch (const std::exception& e) {
                ++stats().failures;
                ++case_failures();
                const std::lock_guard<std::mutex> lock(output());
                std::fprintf(stderr, "test case '%s' threw: %s\n", c.name, e.what());
            }
            slot.start_ns = 0;
            context().clear();
            r.seconds = double(now_ns() - t0) * 1e-9;
            r.assertions = case_assertions();
            const std::lock_guard<std::mutex> lock(output());
            if (r.skipped && require_samples()) {
                r.skipped = false;
                ++stats().failures;
                ++case_failures();
                std::fprintf(stderr, "test case '%s' skipped (%s), but samples are required\n", c.name, r.reason.c_str());
            }
            if (r.skipped) ++skipped_cases;
            if (r.seconds > 0.5 && !opt.times) std::fprintf(stderr, "slow test case (%.1f s): %s\n", r.seconds, c.name);
            if (case_failures()) {
                r.failed = true;
                ++failed_cases;
                std::fprintf(stderr, "  in test case: %s\n", c.name);
            }
        }
    };
    std::vector<std::thread> pool;
    for (int j = 1; j < jobs; ++j) pool.emplace_back(worker, std::ref(slots[std::size_t(j)]));
    worker(slots[0]);
    for (auto& t : pool) t.join();
    done = true;
    watchdog.join();
    if (opt.times) {
        std::vector<const Result*> order;
        for (const Result& r : results) order.push_back(&r);
        std::sort(order.begin(), order.end(), [](const Result* a, const Result* b) { return a->seconds > b->seconds; });
        std::printf("%9s %9s  %-14s %s\n", "seconds", "asserts", "labels", "case");
        for (const Result* r : order)
            std::printf("%9.3f %9ld  %-14s %s%s\n", r->seconds, r->assertions, default_labels(*r->c).c_str(), r->c->name,
                        r->skipped ? ("  [skipped: " + r->reason + "]").c_str() : "");
    }
    std::printf("test cases: %zu | %d failed | %d skipped\nassertions: %ld | %ld failed\nStatus: %s\n", cases.size(), failed_cases.load(), skipped_cases.load(),
                stats().assertions.load(), stats().failures.load(), stats().failures ? "FAILURE" : "SUCCESS");
    return stats().failures ? 1 : 0;
}

}  // namespace harness

#define HARNESS_CAT2(a, b) a##b
#define HARNESS_CAT(a, b) HARNESS_CAT2(a, b)
#define TEST_CASE_L(name, labels)                                                                                                    \
    static void HARNESS_CAT(harness_case_, __LINE__)();                                                                              \
    static const harness::Registrar HARNESS_CAT(harness_reg_, __LINE__)(name, &HARNESS_CAT(harness_case_, __LINE__), __FILE__, labels); \
    static void HARNESS_CAT(harness_case_, __LINE__)()
#define TEST_CASE(name) TEST_CASE_L(name, nullptr)
#define SKIP(reason) throw harness::Skipped{reason}
#define CHECK(expr)                                                                      \
    do {                                                                                 \
        harness::count_assertion();                                                      \
        if (!(expr)) harness::report(__FILE__, __LINE__, #expr, "CHECK");                \
    } while (0)
#define REQUIRE(expr)                                                                    \
    do {                                                                                 \
        harness::count_assertion();                                                      \
        if (!(expr)) {                                                                   \
            harness::report(__FILE__, __LINE__, #expr, "REQUIRE");                       \
            throw harness::RequireFailed{};                                              \
        }                                                                                \
    } while (0)
#define CHECK_NOTHROW(expr)                                                              \
    do {                                                                                 \
        harness::count_assertion();                                                      \
        try { expr; } catch (const std::exception& e_) {                                 \
            harness::report(__FILE__, __LINE__, #expr, "CHECK_NOTHROW", e_.what());     \
        }                                                                                \
    } while (0)
#define REQUIRE_NOTHROW(expr)                                                            \
    do {                                                                                 \
        harness::count_assertion();                                                      \
        try { expr; } catch (const std::exception& e_) {                                 \
            harness::report(__FILE__, __LINE__, #expr, "REQUIRE_NOTHROW", e_.what());   \
            throw harness::RequireFailed{};                                              \
        }                                                                                \
    } while (0)
#define CAPTURE(x) const harness::Capture HARNESS_CAT(harness_capture_, __LINE__)(#x, x)
