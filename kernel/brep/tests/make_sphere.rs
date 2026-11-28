mod make_util;
use make_util::*;
#[test] fn sphere_exact() {
    let r = 1.25;
    let b = brep::make::sphere([1.0, -2.0, 3.0], r).unwrap();
    assert_ok("sphere", &b, 4.0 / 3.0 * PI * r * r * r, 4.0 * PI * r * r, 1e-2);
}
