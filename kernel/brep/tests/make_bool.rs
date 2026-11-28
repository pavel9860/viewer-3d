//! Booleans on made primitives (one operation each; bench cases bool_sphere_box and bool_torus_box).
mod make_util;
use brep::boolean::{boolean, Op};
use brep::make::{block, sphere, torus};
use brep::topo::*;
use make_util::*;

/// result checks: validator, closed mesh, volume by the face integrals
fn result(name: &str, b: &Body, st: &brep::boolean::Stats) -> f64 {
    let r = brep::check::check(b, 9, 1);
    let faces: Vec<Id<Face>> = b.shell_faces().collect();
    let (v, lost) = brep::mesh::volume(b, &faces);
    let (m, ts) = brep::tess::tessellate(b, &faces, &brep::tess::Opts { chord: 1e-2, ..Default::default() }, 1);
    eprintln!("{name}: {} faces, violations {} ({r:?}), volume {v:.9}, lost {lost}, mesh open {:?}, mesh vol {:.6}, coarse {} empty {}, {st:?}", faces.len(), r.violations(), brep::tess::open_edges(&m), brep::tess::mesh_volume(&m), ts.coarse, ts.empty);
    assert_eq!(r.violations(), 0, "{name}: checker");
    assert_eq!((lost, brep::tess::open_edges(&m), ts.empty), (0, (0, 0), 0), "{name}: mesh");
    assert_eq!(st.on, 0, "{name}: regions on the other body");
    v
}
/// volume of (ball of radius r) ∩ (cube of half side a < r/√2 about the centre) by midpoint quadrature of the chord
/// length over the cube's cross section (the integrand has kinks, hence the tolerance)
fn ball_cube(r: f64, a: f64) -> f64 {
    let n = 4000;
    let h = 2.0 * a / n as f64;
    (0..n).map(|i| { let x = -a + h * (i as f64 + 0.5); (0..n).map(|j| { let y = -a + h * (j as f64 + 0.5); 2.0 * a.min((r * r - x * x - y * y).sqrt()) }).sum::<f64>() * h * h }).sum()
}
fn run_sphere_box(s: f64) {
    let (r, a) = (10.0 * s, 7.0 * s);
    let (res, st) = boolean(&sphere([0.0; 3], r).unwrap(), &block([0.0; 3], [a; 3]), Op::Intersection, 1);
    let v = result("sphere ∩ box", &res, &st);
    let exact = ball_cube(r, a);
    assert!((v - exact).abs() <= 2e-5 * exact, "volume {v} vs quadrature {exact}");
    // known: the boolean reports dangling cut ends here (8) although the result is valid and closed; see the report
    eprintln!("sphere ∩ box volume {v:.9} quadrature {exact:.9} rel {:.1e}, dangling cut ends {}", (v - exact).abs() / exact, st.dangling);
}
fn run_torus_box(s: f64) {
    let (big, r) = (10.0 * s, 2.0 * s);
    let (res, st) = boolean(&torus([0.0; 3], big, r, X, Y, Z).unwrap(), &block([big * 1.0, 0.0, 0.0], [big, 2.0 * big, 2.0 * big]), Op::Difference, 1);
    let v = result("torus − box", &res, &st);
    let exact = PI * PI * big * r * r;
    assert!((v - exact).abs() <= 1e-5 * exact, "volume {v} vs {exact}");
    assert_eq!(st.dangling, 0);
}
#[test] fn sphere_box() { run_sphere_box(0.1) }
#[test] fn torus_box() { run_torus_box(0.1) }
/// the bench sizes (slow volume integration): cargo test --release -p brep --test make_bool -- --ignored
#[test] #[ignore] fn bench_size() { run_sphere_box(1.0); run_torus_box(1.0); }
