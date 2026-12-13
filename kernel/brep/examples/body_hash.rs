//! Prints a 64-bit FNV hash of every imported Body: vertex coordinate bits, edge parameters and ends, curve and
//! surface samples, loop/coedge/face/shell structure and origins.
//! Usage: body_hash LIST.tsv|FILE.stp [--time N] [--workers W] [--bool]   (--time N: best-of-N import time in ms instead of hashes;
//! --bool: hash of A-B, A^B, AuB of the largest closed shell with a z-cylinder through its box centre, as `brep bool`)
use brep::step::import_with;
use std::time::Instant;

use brep::hash::body_hash as hash;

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
    let mesh_mode = args.iter().any(|a| a == "--mesh");
    for f in &files {
        if args.iter().any(|a| a == "--cgm") { if let Some((h, t)) = brep::hash::cgm_mesh_hash(&std::fs::read(f).unwrap(), workers) { println!("{h:016x} {t} triangles {}", f.rsplit('/').next().unwrap()); } continue; }
        if mesh_mode { if let Some((h, t)) = brep::hash::step_mesh_hash(&std::fs::read(f).unwrap(), workers) { println!("{h:016x} {t} triangles {}", f.rsplit('/').next().unwrap()); } continue; }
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
