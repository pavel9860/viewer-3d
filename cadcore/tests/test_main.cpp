#include <cstdlib>
#include <cstdio>
#include <string>

#include "harness.hpp"

// cadcore_tests [NAME_PART] [--filter S] [--exclude S]... [--label L] [--exclude-label L] [--list] [--times]
//               [--timeout SECONDS] [--jobs N] [--threads N] [--long] [--require-samples]
// NAME_PART / --filter: cases whose name contains it; --label: cases with that label (unit, grammar,
// corpus, fuzz, perf); --times: duration and assertions of every case, slowest first;
// --jobs: cases run in parallel; --threads: cap of the decoder threads (sets CADCORE_THREADS; the tests pass
// no thread count of their own except where they compare 1 against many, and those are capped too);
// --long: the fuzz cases run 100x the iterations;
// --timeout: per-case limit (default 120 s; CADCORE_CASE_TIMEOUT), exceeding it ends the process with status 3.
int main(int argc, char** argv) {
    harness::Options o;
    if (const char* j = std::getenv("CADCORE_TEST_JOBS")) o.jobs = std::atoi(j);
    if (const char* t = std::getenv("CADCORE_CASE_TIMEOUT")) o.timeout = std::atof(t);
    for (int i = 1; i < argc; ++i) {
        const std::string a = argv[i];
        auto value = [&]() -> std::string {
            if (i + 1 >= argc) {
                std::fprintf(stderr, "missing value for %s\n", a.c_str());
                std::exit(2);
            }
            return argv[++i];
        };
        if (a == "--filter") o.filter = value();
        else if (a == "--exclude") o.exclude.push_back(value());
        else if (a == "--label") o.label = value();
        else if (a == "--exclude-label") o.exclude_label = value();
        else if (a == "--list") o.list = true;
        else if (a == "--times") o.times = true;
        else if (a == "--timeout") o.timeout = std::atof(value().c_str());
        else if (a == "--threads") setenv("CADCORE_THREADS", value().c_str(), 1);
        else if (a == "--long") setenv("CADCORE_FUZZ_LONG", "1", 1);
        else if (a == "--jobs") o.jobs = std::atoi(value().c_str());
        else if (a == "--require-samples") harness::require_samples() = true;
        else if (a.rfind("--", 0) == 0) {
            std::fprintf(stderr, "unknown option %s\n", a.c_str());
            return 2;
        } else o.filter = a;
    }
    return harness::run_all(o);
}
