//! Build time of the primitives (bench cases prim_*): 1000 bodies, minimum of 5 runs, one thread.
//! cargo test --release -j2 -p brep --test make_speed -- --ignored --nocapture
mod make_util;
use brep::make::*;
use brep::topo::Body;
use make_util::*;

fn time(name: &str, mut f: impl FnMut() -> Body) {
    let best = (0..5).map(|_| { let t = std::time::Instant::now(); let mut n = 0; for _ in 0..1000 { n += std::hint::black_box(f()).faces.len(); } std::hint::black_box(n); t.elapsed() }).min().unwrap();
    eprintln!("{name:<22} {:>8.1} ms per 1000  ({:.2} us per body)", best.as_secs_f64() * 1e3, best.as_secs_f64() * 1e3);
}
#[test] #[ignore] fn build_1000() {
    time("prim_box", || block([0.0; 3], [5.0, 10.0, 15.0]));
    time("prim_cyl", || cylinder([0.0; 3], 5.0, 10.0, X, Y, Z));
    time("prim_sphere", || sphere([0.0; 3], 5.0).unwrap());
    time("prim_cone", || cone([0.0; 3], 5.0, 2.0, 10.0, X, Y, Z).unwrap());
    time("prim_cone_pointed", || cone([0.0; 3], 5.0, 0.0, 10.0, X, Y, Z).unwrap());
    time("prim_torus", || torus([0.0; 3], 10.0, 2.0, X, Y, Z).unwrap());
    let rect = Profile { o: [0.0; 3], x: X, y: Y, outer: Ring::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [0.0, 5.0]]), holes: vec![Ring::circle([5.0, 2.5], 1.0)] };
    time("extrude_rect_hole", || extrude(&rect, [0.0, 0.0, 3.0]).unwrap());
    let tube = Profile { o: [0.0; 3], x: X, y: Z, outer: Ring::polygon(&[[3.0, 0.0], [5.0, 0.0], [5.0, 4.0], [3.0, 4.0]]), holes: vec![] };
    time("revolve_tube_full", || revolve(&tube, [0.0; 3], Z, 2.0 * PI).unwrap());
    time("revolve_tube_90deg", || revolve(&tube, [0.0; 3], Z, 0.5 * PI).unwrap());
}
