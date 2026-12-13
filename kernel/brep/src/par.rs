//! Deterministic parallel map on a persistent pool: work-stealing over indices, results in index order.
//!
//! The pool (at most `MAX_HELPERS` threads, started on first use, std only) removes the thread spawn cost of
//! small operations; a call with one worker, or with one item, runs inline. The calling thread always works too,
//! so a nested `map` (called from inside a job) cannot deadlock: it finishes its own indices without waiting for
//! helpers that never started. The result is independent of the worker count and of timing.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

/// the kernel's thread budget: workers per operation, callers included (the pool has one helper fewer)
pub const WORKERS: usize = 4;

/// background threads of the pool (callers add themselves)
const MAX_HELPERS: usize = WORKERS - 1;

type Job = Box<dyn FnOnce() + Send>;
struct Pool { q: Mutex<VecDeque<Job>>, cv: Condvar }

fn pool() -> &'static Pool {
    static P: OnceLock<&'static Pool> = OnceLock::new();
    P.get_or_init(|| {
        let p: &'static Pool = Box::leak(Box::new(Pool { q: Mutex::new(VecDeque::new()), cv: Condvar::new() }));
        #[cfg(not(target_arch = "wasm32"))]
        for _ in 0..MAX_HELPERS {
            std::thread::spawn(move || loop {
                let job = { let mut q = p.q.lock().unwrap(); loop { if let Some(j) = q.pop_front() { break j; } q = p.cv.wait(q).unwrap(); } };
                job();
            });
        }
        p
    })
}

// wasm32 has no threads of its own: after queueing jobs the caller asks the host (one JS pool shared with decoding and
// rendering) for `n` helpers; each runs `helper_main`, which drains the queue and returns, so no worker stays occupied
#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
unsafe extern "C" { fn host_request_helpers(n: u32); }

/// run queued jobs until the queue is empty (called by a host worker)
#[cfg(target_arch = "wasm32")]
pub fn helper_main() {
    loop {
        let job = pool().q.lock().unwrap().pop_front();
        match job { Some(j) => j(), None => return }
    }
}

/// helpers that registered while the call is open; the call closes it before the borrowed closure goes away
struct Gate { open: bool, active: usize, failed: bool }
struct Shared { gate: Mutex<Gate>, idle: Condvar }

pub fn map<T: Send>(n: usize, workers: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let helpers = workers.clamp(1, n.max(1)).min(MAX_HELPERS + 1) - 1;
    if helpers == 0 { return (0..n).map(f).collect(); }
    let next = AtomicUsize::new(0);
    let parts: Mutex<Vec<(usize, T)>> = Mutex::new(Vec::with_capacity(n));
    let work = || {
        let mut out = vec![];
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= n { break; }
            out.push((i, f(i)));
        }
        parts.lock().unwrap().extend(out);
    };
    let sh = Arc::new(Shared { gate: Mutex::new(Gate { open: true, active: 0, failed: false }), idle: Condvar::new() });
    // SAFETY: a helper dereferences `work` only between registering (gate open) and deregistering; the caller closes
    // the gate and waits for every registered helper before `work`, `f`, `next` and `parts` are dropped
    let fat: [usize; 2] = unsafe { std::mem::transmute::<*const (dyn Fn() + '_), [usize; 2]>(&work as *const (dyn Fn() + '_)) };
    {
        let mut q = pool().q.lock().unwrap();
        for _ in 0..helpers {
            let sh = sh.clone();
            q.push_back(Box::new(move || {
                { let mut g = sh.gate.lock().unwrap(); if !g.open { return; } g.active += 1; }
                let w: *const (dyn Fn() + Sync) = unsafe { std::mem::transmute::<[usize; 2], *const (dyn Fn() + Sync)>(fat) };
                let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { (*w)() })).is_ok();
                let mut g = sh.gate.lock().unwrap();
                g.active -= 1;
                g.failed |= !ok;
                if g.active == 0 { sh.idle.notify_all(); }
            }));
        }
    }
    pool().cv.notify_all();
    #[cfg(target_arch = "wasm32")]
    unsafe { host_request_helpers(helpers as u32) }
    // a panic here must not unwind past the gate: helpers may still be running `work`
    let own = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&work));
    let mut g = sh.gate.lock().unwrap();
    g.open = false;
    while g.active > 0 { g = sh.idle.wait(g).unwrap(); }
    let failed = g.failed;
    drop(g);
    if let Err(panic) = own { std::panic::resume_unwind(panic); }
    assert!(!failed, "a pool worker panicked");
    let mut parts = parts.into_inner().unwrap();
    parts.sort_unstable_by_key(|p| p.0);
    parts.into_iter().map(|p| p.1).collect()
}
