mod make_util;
use make_util::*;

fn closed(r0: f64, r1: f64, h: f64) -> (f64, f64) {
    let slant = (h * h + (r0 - r1) * (r0 - r1)).sqrt();
    (PI * h / 3.0 * (r0 * r0 + r0 * r1 + r1 * r1), PI * (r0 + r1) * slant + PI * (r0 * r0 + r1 * r1))
}
fn run(name: &str, r0: f64, r1: f64, h: f64, x: [f64; 3], y: [f64; 3], z: [f64; 3]) {
    let b = brep::make::cone([0.3, -0.2, 0.1], r0, r1, h, x, y, z).unwrap();
    let (v, a) = closed(r0, r1, h);
    assert_tol(name, &b, v, a, 1e-2, 1e-5);
}
#[test] fn frustum_narrowing() { run("frustum r0>r1", 1.5, 0.5, 2.0, X, Y, Z) }
#[test] fn frustum_widening() { run("frustum r0<r1", 0.5, 1.5, 2.0, X, Y, Z) }
#[test] fn pointed_up() { run("cone apex up", 1.2, 0.0, 2.0, X, Y, Z) }
#[test] fn pointed_down() { run("cone apex down", 0.0, 1.2, 2.0, X, Y, Z) }
#[test] fn tilted_frame() {
    let (s, c) = 0.6f64.sin_cos();
    run("cone tilted", 1.0, 0.0, 1.5, [1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]);
    run("frustum tilted", 1.0, 0.4, 1.5, [1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]);
}
#[test] fn equal_radii_is_a_cylinder() {
    let b = brep::make::cone([0.0; 3], 1.0, 1.0, 2.0, X, Y, Z).unwrap();
    assert_eq!(b.faces.len(), 3);
    assert_tol("cone r0 == r1", &b, PI * 2.0, 2.0 * PI * 2.0 + 2.0 * PI, 1e-2, 1e-5);
}
#[test] fn rejects_bad_parameters() {
    for (r0, r1, h) in [(0.0, 0.0, 1.0), (-1.0, 1.0, 1.0), (1.0, -1.0, 1.0), (1.0, 0.5, 0.0), (1.0, 0.5, -1.0), (f64::NAN, 1.0, 1.0), (1.0, 0.5, f64::INFINITY)] {
        assert!(brep::make::cone([0.0; 3], r0, r1, h, X, Y, Z).is_err(), "{r0} {r1} {h}");
    }
}
