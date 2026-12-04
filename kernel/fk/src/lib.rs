//! fk: the pure functional modelling layer. Text language -> op graph -> memoised parallel evaluation -> JSON report.
//! See ARCHITECTURE.md.
pub mod describe;
pub mod diag;
pub mod eval;
pub mod graph;
pub mod lang;
pub mod ops;
pub mod report;
pub mod select;
pub mod sketch;
pub mod units;
pub mod value;

use diag::Diag;
use eval::{evaluate, Evaluation, Memo};
use graph::Graph;
use report::{Json, Timings};
use std::time::Instant;

/// Parse and lower a document (no evaluation): all syntax and kind errors found, plus the graph of what is valid.
pub fn compile(src: &str) -> (Graph, Vec<Diag>, Timings) {
    let t0 = Instant::now();
    let (prog, mut diags) = lang::parse::parse(src);
    let t1 = Instant::now();
    let (graph, d2) = graph::lower(&prog);
    diags.extend(d2);
    let t = Timings { parse_ms: (t1 - t0).as_secs_f64() * 1e3, lower_ms: t1.elapsed().as_secs_f64() * 1e3, ..Default::default() };
    (graph, diags, t)
}

/// One document run: compile, then evaluate whatever lowered (so a document with an error still reports the rest).
pub struct Run { pub src: String, pub graph: Graph, pub diags: Vec<Diag>, pub eval: Evaluation, pub timings: Timings, pub workers: usize }
impl Run {
    pub fn report(&self) -> Json { report::report(&self.src, &self.graph, &self.eval, &self.diags, self.timings, self.workers) }
    /// Determinism fingerprint: digest of each let/export result in order.
    pub fn hashes(&self) -> Vec<u64> { report::hashes(&self.graph, &self.eval) }
}

/// Compile and evaluate `src` with `workers` threads (at most `brep::par::WORKERS`), reusing `memo`.
pub fn run(src: &str, memo: &mut Memo, workers: usize) -> Run {
    let workers = workers.clamp(1, brep::par::WORKERS);
    let (graph, diags, mut timings) = compile(src);
    let t = Instant::now();
    let eval = evaluate(&graph, memo, workers);
    timings.eval_ms = t.elapsed().as_secs_f64() * 1e3;
    Run { src: src.to_string(), graph, diags, eval, timings, workers }
}
