use kcore::dmath::*;
fn ulps(a: f64, b: f64) -> f64 { if a == b { 0.0 } else { (a - b).abs() / b.abs().max(1e-300) / f64::EPSILON } }
#[test]
fn matches_std_within_a_few_ulps() {
    let mut r = kcore::Rng(7);
    let mut worst = [0f64; 10];
    for _ in 0..200_000 {
        let x = r.f() * 20.0; let y = r.f() * 20.0; let u = r.f();
        let (s, c) = sin_cos(x);
        for (k, (a, b)) in [(s, x.sin()), (c, x.cos()), (atan(x), x.atan()), (atan2(y, x), y.atan2(x)), (hypot(x, y), x.hypot(y)), (asin(u), u.asin()), (acos(u), u.acos()), (exp(x), x.exp()), (ln(x.abs() + 1e-3), (x.abs() + 1e-3).ln()), (asinh(x), x.asinh())].into_iter().enumerate() {
            if b.abs() > 1e-12 { worst[k] = worst[k].max(ulps(a, b)); }
        }
        assert!((sinh(u * 5.0) - (u * 5.0).sinh()).abs() < 1e-13 && (cosh(u * 5.0) - (u * 5.0).cosh()).abs() < 1e-13);
    }
    println!("worst ulps {worst:?}");
    assert!(worst.iter().all(|&w| w < 8.0), "{worst:?}");
}
