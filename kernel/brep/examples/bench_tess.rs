//! Tessellation benchmark on the CASES.md cases: `tess:<file>` (STEP list, chord 0.01 mm absolute) and `tess_sphere`
//! (r 10, chord 0.001). Minimum of 3 runs at 1 and 4 workers; triangles, open/non-manifold edges, largest measured
//! deviation (mm), faces over budget (coarse) and without triangles (empty).
//! Usage: bench_tess LIST.tsv
use brep::tess::{open_edges, tessellate, Opts};
use brep::topo::Body;
use std::time::Instant;

fn run(name: &str, b: &Body, chord: f64, scale: f64) {
    let o = Opts { chord, ..Default::default() };
    let mut line = format!("{name:<24}");
    for w in [1, 4] {
        let mut best = f64::MAX;
        let mut res = (0, 0, 0, 0.0f64, 0, 0);
        for _ in 0..3 {
            let t = Instant::now();
            // one call over every shell's faces (shells share no edges): the faces are meshed in one parallel pass,
            // not shell by shell (a sewn model has thousands of small shells); open edges counted per closed shell
            let shells: Vec<_> = b.shells.iter().map(|(_, sh)| sh).collect();
            let faces: Vec<_> = shells.iter().flat_map(|sh| sh.faces.iter().copied()).collect();
            let (m, st) = tessellate(b, &faces, &o, w);
            // the time is the tessellation only: the checks below are not part of it
            best = best.min(t.elapsed().as_secs_f64() * 1e3);
            let mut r = (m.tri.len(), 0, open_edges(&m).1, st.max_dev, st.coarse, st.empty);
            let mut start = 0u32;
            let mut closed_tris = brep::tess::Mesh { pos: m.pos.clone(), ..Default::default() };
            for sh in &shells {
                let end = start + sh.faces.len() as u32;
                if sh.closed { for (t, &f) in m.tri.iter().zip(&m.face) { if f >= start && f < end { closed_tris.tri.push(*t); closed_tris.face.push(f); } } }
                start = end;
            }
            r.1 = open_edges(&closed_tris).0;
            res = r;
        }
        line += &format!(" | w{w} {best:9.2} ms");
        if w == 4 { line += &format!(" | tris {:8} open {} nonman {} dev {:.2e} mm coarse {} empty {}", res.0, res.1, res.2, res.3 * scale, res.4, res.5); }
    }
    println!("{line}");
}

fn main() {
    let list = std::env::args().nth(1).expect("usage: bench_tess LIST.tsv");
    for path in std::fs::read_to_string(list).unwrap().lines().filter(|l| !l.is_empty()).map(|l| l.rsplit('\t').next().unwrap().to_string()) {
        let im = brep::step::import(&path).unwrap();
        let name = path.rsplit('/').next().unwrap();
        // the import is normalized to a unit diagonal: 0.01 mm in model units
        run(name, &im.body, 0.01 / im.diag, im.diag);
    }
    run("tess_sphere", &brep::make::sphere([0.0; 3], 10.0).unwrap(), 0.001, 1.0);
}
