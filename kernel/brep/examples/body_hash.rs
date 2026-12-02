//! Prints a 64-bit FNV hash of every imported Body: vertex coordinate bits, edge parameters and ends, curve and
//! surface samples, loop/coedge/face/shell structure and origins.
//! Usage: body_hash LIST.tsv|FILE.stp [--time N] [--workers W] [--bool]   (--time N: best-of-N import time in ms instead of hashes;
//! --bool: hash of A-B, A^B, AuB of the largest closed shell with a z-cylinder through its box centre, as `brep bool`)
use brep::step::import_with;
use brep::topo::*;
use std::time::Instant;

struct H(u64);
impl H {
    fn u(&mut self, x: u64) { for b in x.to_le_bytes() { self.0 = (self.0 ^ b as u64).wrapping_mul(0x100000001b3); } }
    fn f(&mut self, x: f64) { self.u(x.to_bits()); }
}

fn hash(b: &Body, diag: f64, unsupported: &std::collections::HashMap<String, usize>) -> u64 {
    let mut h = H(0xcbf29ce484222325);
    h.f(b.tol); h.f(diag);
    for (_, v) in b.vertices.iter() { v.p.iter().for_each(|&x| h.f(x)); h.f(v.tol); }
    for (_, e) in b.edges.iter() {
        h.u(e.v[0].0 as u64); h.u(e.v[1].0 as u64); e.t.iter().for_each(|&x| h.f(x)); h.f(e.tol); h.u(e.origin.op as u64); h.u(e.origin.src as u64);
        match &e.curve {
            None => h.u(0),
            Some(c) => { h.u(1); let (a, z) = c.range(); h.f(a); h.f(z); for k in 0..=6 { let (p, d, _) = c.ev(a + (z - a) * k as f64 / 6.0); p.iter().chain(&d).for_each(|&x| h.f(x)); } h.u(c.periodic() as u64); }
        }
    }
    for (_, c) in b.coedges.iter() { h.u(c.edge.0 as u64); h.u(c.sense as u64); }
    for (_, l) in b.loops.iter() { h.u(l.coedges.len() as u64); l.coedges.iter().for_each(|c| h.u(c.0 as u64)); }
    for (_, f) in b.faces.iter() {
        h.u(f.sense as u64); h.f(f.tol); h.u(f.origin.op as u64); h.u(f.origin.src as u64);
        h.u(f.loops.len() as u64); f.loops.iter().for_each(|l| h.u(l.0 as u64));
        let d = f.surface.dom(); d.iter().for_each(|&x| h.f(x));
        for i in 0..=4 { for j in 0..=4 { let s = f.surface.ev(d[0] + (d[1] - d[0]) * i as f64 / 4.0, d[2] + (d[3] - d[2]) * j as f64 / 4.0); s.p.iter().chain(&s.u).chain(&s.v).for_each(|&x| h.f(x)); } }
    }
    for (_, s) in b.shells.iter() { h.u(s.closed as u64); h.u(s.faces.len() as u64); s.faces.iter().for_each(|f| h.u(f.0 as u64)); }
    let mut u: Vec<_> = unsupported.iter().collect();
    u.sort();
    for (k, n) in u { k.bytes().for_each(|c| h.u(c as u64)); h.u(*n as u64); }
    h.0
}

fn bool_hashes(im: &brep::step::Import, workers: usize) {
    use brep::boolean::{boolean, Op};
    let b = &im.body;
    let Some(sh) = b.shells.iter().map(|x| x.1).filter(|s| s.closed).max_by_key(|s| s.faces.len()) else { return };
    let a = b.extract(&sh.faces);
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for (_, v) in a.vertices.iter() { for k in 0..3 { lo[k] = lo[k].min(v.p[k]); hi[k] = hi[k].max(v.p[k]); } }
    let c = [0, 1, 2].map(|k| 0.5 * (lo[k] + hi[k]));
    let r = 0.2 * (hi[0] - lo[0]).min(hi[1] - lo[1]).max(1e-3);
    let cyl = brep::make::cylinder(c, r, (hi[2] - lo[2]).max(r), [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    for op in [Op::Difference, Op::Intersection, Op::Union] {
        let (res, _) = boolean(&a, &cyl, op, workers);
        println!("{:016x} {op:?} {}", hash(&res, im.diag, &Default::default()), res.stats());
    }
}

fn main() {
    let bool_mode = std::env::args().any(|a| a == "--bool");
    let args: Vec<String> = std::env::args().collect();
    let reps: usize = args.iter().position(|a| a == "--time").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(0);
    let workers: usize = args.iter().position(|a| a == "--workers").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(4);
    let files: Vec<String> = if args[1].ends_with(".tsv") { std::fs::read_to_string(&args[1]).unwrap().lines().filter(|l| !l.is_empty()).map(|l| l.rsplit('\t').next().unwrap().to_string()).collect() } else { vec![args[1].clone()] };
    for f in &files {
        let mut best = f64::MAX;
        for _ in 0..reps.max(1) {
            let t = Instant::now();
            let im = import_with(f, workers).unwrap();
            best = best.min(t.elapsed().as_secs_f64() * 1e3);
            if reps == 0 && bool_mode { bool_hashes(&im, workers); }
            else if reps == 0 { println!("{:016x} {} {}", hash(&im.body, im.diag, &im.unsupported), im.body.stats(), f.rsplit('/').next().unwrap()); }
        }
        if reps > 0 { println!("{best:9.1} ms  {}", f.rsplit('/').next().unwrap()); }
    }
}
