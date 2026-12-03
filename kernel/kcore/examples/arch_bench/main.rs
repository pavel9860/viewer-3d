//! Architecture benchmarks, native reference for the browser tests (web/index.html). Usage:
//!   arch_bench                run all: thread scaling and determinism, worker transfer, incremental recompute, hashing,
//!                             persistent naming, assembly instancing (BVH, pick, cull) on synthetic workloads
//!   arch_bench real DIR       real parts and an assembly exported by tools/export_parts.py; also writes DIR/parts.bin + parts.idx
mod bench;
mod real;
use std::time::Instant;
fn ms(t: Instant) -> f64 { t.elapsed().as_secs_f64() * 1e3 }

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.get(1).map(String::as_str) == Some("real") { real::run(&a[2]); return; }
    bench::determinism(); bench::transfer(); bench::incremental(); bench::hashing(); bench::naming(); bench::assembly();
}
