// Parallel execution with a bounded number of threads (cadcore uses at most 6).
//
// Tasks are collected first and run by run_all(); results are written by the tasks into
// caller-owned slots, so output order never depends on scheduling. Builds without threads
// (WebAssembly without pthreads) run the tasks in order on the calling thread.
#pragma once

#include <algorithm>
#include <cstddef>
#include <functional>
#include <vector>

namespace cadcore {

constexpr unsigned kMaxThreads = 6;

// Per-piece output of a parallel loop, one cache line each: neighbouring pieces written by
// different threads would otherwise share cache lines (false sharing).
template <class T> struct alignas(64) Slot {
    T value;
};

// Threads to use for a request of `requested`, capped at kMaxThreads. 0 asks for the default: the
// CADCORE_THREADS environment variable when set to a positive number, else every core.
unsigned thread_count(unsigned requested);

// Cost model for splitting work. Dispatching a batch and joining it costs about 10-16 us (measured on
// the persistent pool: an empty batch of 2..6 tasks), and a worker that is woken late or preempted
// holds the join back. A piece therefore carries at least kMinPieceNs of work (dispatch stays under
// about 6 % of a piece), and a loop that can take more pieces than threads gets up to `per_thread`
// of them per thread, so that a late worker takes fewer pieces instead of stalling the whole batch.
constexpr double kMinPieceNs = 250'000;
// Pieces for `items` items of about `ns_per_item` nanoseconds each: 1 on one thread or for small
// work, otherwise work / kMinPieceNs, at most thread_count(threads) * per_thread.
std::size_t pieces_for(std::size_t items, double ns_per_item, unsigned threads, unsigned per_thread = 1);

// Runs every task on up to `threads` threads and waits. The first exception thrown by a task
// (in task order) is rethrown after all tasks have finished.
void run_all(std::vector<std::function<void()>>& tasks, unsigned threads);

// Splits [0, n) into contiguous ranges of at least `grain` items and calls fn(begin, end) for each,
// on up to `threads` threads.
void parallel_for(std::size_t n, std::size_t grain, unsigned threads, const std::function<void(std::size_t, std::size_t)>& fn);

// Appends the vectors piece(0) .. piece(n-1) to dst: one resize, then the copies in parallel.
template <class T, class Piece> void append_all(std::vector<T>& dst, std::size_t n, Piece&& piece, unsigned threads) {
    std::vector<std::size_t> at(n + 1, dst.size());
    for (std::size_t k = 0; k < n; ++k) at[k + 1] = at[k] + piece(k).size();
    if (at[n] == dst.size()) return;
    dst.resize(at[n]);
    parallel_for(n, 1, threads, [&](std::size_t b, std::size_t e) {
        for (std::size_t k = b; k < e; ++k) std::copy(piece(k).begin(), piece(k).end(), dst.begin() + std::ptrdiff_t(at[k]));
    });
}

}  // namespace cadcore
