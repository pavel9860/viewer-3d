//! Boolean benchmark and verification on the CASES.md cases.
//! Usage: bench_bool [CASE...] [--reps N] [--verify]    (no case = all; `--verify`: volume, checker, closed mesh)
//! Timing = the operation only (inputs prebuilt), minimum of N runs after one warm-up, at 1 and at 4 workers.
//! The result hash must be equal at 1 and 4 workers.
use brep::boolean::{boolean_many, boolean_with, Op};
use brep::face_cache::FaceCache;
use brep::make::{block, cylinder, sphere, torus};
use brep::topo::*;
use std::f64::consts::PI;
use std::time::Instant;

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];
const O: [f64; 3] = [0.0; 3];

struct H(u64);
impl H {
    fn u(&mut self, x: u64) { for b in x.to_le_bytes() { self.0 = (self.0 ^ b as u64).wrapping_mul(0x100000001b3); } }
    fn f(&mut self, x: f64) { self.u(x.to_bits()) }
}
/// FNV hash of the whole body: coordinates, curve samples, structure, origins
fn hash(b: &Body) -> u64 {
    let mut h = H(0xcbf29ce484222325);
    for (_, v) in b.vertices.iter() { v.p.iter().for_each(|&x| h.f(x)); h.f(v.tol); }
    for (_, e) in b.edges.iter() {
        h.u(e.v[0].0 as u64); h.u(e.v[1].0 as u64); e.t.iter().for_each(|&x| h.f(x)); h.f(e.tol); h.u(e.origin.src as u64);
        if let Some(c) = &e.curve { for k in 0..=6 { let (p, d, _) = c.ev(e.t[0] + (e.t[1] - e.t[0]) * k as f64 / 6.0); p.iter().chain(&d).for_each(|&x| h.f(x)); } }
    }
    for (_, c) in b.coedges.iter() { h.u(c.edge.0 as u64); h.u(c.sense as u64); }
    for (_, l) in b.loops.iter() { h.u(l.coedges.len() as u64); l.coedges.iter().for_each(|c| h.u(c.0 as u64)); }
    for (_, f) in b.faces.iter() { h.u(f.sense as u64); h.u(f.origin.src as u64); f.loops.iter().for_each(|l| h.u(l.0 as u64)); }
    for (_, s) in b.shells.iter() { s.faces.iter().for_each(|f| h.u(f.0 as u64)); }
    h.0
}

struct Case { name: String, a: Body, tools: Vec<Body>, op: Op, exact: Option<f64>, batch: bool }

fn plate(n: usize, batch: bool) -> Case {
    let tools = (0..n * n).map(|k| { let (i, j) = ((k / n) as f64, (k % n) as f64); cylinder([-50.0 + (i + 0.5) * 100.0 / n as f64, -50.0 + (j + 0.5) * 100.0 / n as f64, 0.0], 2.0, 5.0, X, Y, Z) }).collect();
    Case { name: format!("bool_plate_{n}{}", if batch { "_batch" } else { "" }), a: block(O, [50.0, 50.0, 2.5]), tools, op: Op::Difference, exact: Some(50000.0 - (n * n) as f64 * PI * 4.0 * 5.0), batch }
}
fn cases() -> Vec<Case> {
    let one = |name: &str, a: Body, b: Body, op, exact| Case { name: name.into(), a, tools: vec![b], op, exact, batch: false };
    vec![
        one("bool_box_cyl", block(O, [10.0; 3]), cylinder(O, 4.0, 15.0, X, Y, Z), Op::Difference, Some(8000.0 - PI * 16.0 * 20.0)),
        one("bool_sphere_box", sphere(O, 10.0).unwrap(), block(O, [7.0; 3]), Op::Intersection, None),
        one("bool_tee", cylinder(O, 5.0, 20.0, Y, Z, X), cylinder(O, 5.0, 20.0, Z, X, Y), Op::Union, Some(2.0 * PI * 25.0 * 40.0 - 16.0 / 3.0 * 125.0)),
        one("bool_torus_box", torus(O, 10.0, 2.0, X, Y, Z).unwrap(), block([10.0, 0.0, 0.0], [10.0, 20.0, 20.0]), Op::Difference, Some(PI * PI * 10.0 * 4.0)),
        plate(4, false), plate(8, false), plate(4, true), plate(8, true), plate(16, true),
    ]
}

fn run(c: &Case, w: usize) -> Body {
    if c.batch { boolean_many(&c.a, &c.tools.iter().collect::<Vec<_>>(), c.op, w).0 }
    else { let cache = FaceCache::default(); c.tools.iter().fold(c.a.clone(), |a, t| boolean_with(&a, t, c.op, w, &cache).0) }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let reps: usize = args.iter().position(|a| a == "--reps").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(5);
    let verify = args.iter().any(|a| a == "--verify");
    let want: Vec<&String> = args.iter().enumerate().filter(|(i, a)| !a.starts_with("--") && (*i == 0 || args[*i - 1] != "--reps")).map(|x| x.1).collect();
    for c in cases().iter().filter(|c| want.is_empty() || want.iter().any(|w| **w == c.name)) {
        let mut hashes = vec![];
        let mut line = format!("{:<22}", c.name);
        for w in [1usize, 4] {
            let mut r = run(c, w);
            let mut best = f64::MAX;
            for _ in 0..reps { let t = Instant::now(); r = run(c, w); best = best.min(t.elapsed().as_secs_f64() * 1e3); }
            hashes.push(hash(&r));
            line += &format!(" w{w} {best:9.3} ms");
            if verify && w == 1 {
                let faces: Vec<Id<Face>> = r.shell_faces().collect();
                let rep = brep::check::check(&r, 9, 1);
                let (v, lost) = brep::mesh::volume(&r, &faces);
                let (m, ts) = brep::tess::tessellate(&r, &faces, &brep::tess::Opts { chord: 1e-2, ..Default::default() }, 1);
                let rel = c.exact.map(|e| (v - e).abs() / e);
                line += &format!(" | faces {} viol {} vol {v:.6} rel {:?} lost {lost} open {:?} empty {}", faces.len(), rep.violations(), rel, brep::tess::open_edges(&m), ts.empty);
            }
        }
        println!("{line} | hash 1w==4w: {} {:016x}", hashes[0] == hashes[1], hashes[0]);
    }
}
