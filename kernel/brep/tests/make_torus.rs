mod make_util;
use make_util::*;

fn tilted() -> (V3, V3, V3) { let (s, c) = 0.6f64.sin_cos(); ([1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]) }
type V3 = [f64; 3];

#[test] fn torus_exact() {
    let (big, r) = (0.6, 0.25);
    let b = brep::make::torus([0.5, 1.0, -1.0], big, r, X, Y, Z).unwrap();
    assert_tol("torus", &b, 2.0 * PI * PI * big * r * r, 4.0 * PI * PI * big * r, 1e-2, 1e-8);
}
#[test] fn torus_tilted_frame() {
    let (x, y, z) = tilted();
    let (big, r) = (0.5, 0.2);
    let b = brep::make::torus([0.0, 0.0, 0.0], big, r, x, y, z).unwrap();
    assert_ok("torus tilted", &b, 2.0 * PI * PI * big * r * r, 4.0 * PI * PI * big * r, 1e-2);
}
#[test] fn torus_rejects_bad_parameters() {
    for (big, r) in [(1.0, 1.0), (0.5, 1.0), (1.0, 0.0), (1.0, -1.0), (f64::NAN, 1.0), (f64::INFINITY, 0.5), (2.0, f64::NAN)] {
        assert!(brep::make::torus([0.0; 3], big, r, X, Y, Z).is_err(), "{big} {r}");
    }
    assert!(brep::make::torus([0.0; 3], 2.0, 0.5, X, X, Z).is_err());
    assert!(brep::make::torus([0.0; 3], 2.0, 0.5, X, Z, Y).is_err(), "left-handed frame");
}
