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

#[test]
fn atan_of_tan_round_trip_rate() {
    let mut r = kcore::Rng(11);
    let (mut own, mut std_, mut own_fixed) = (0, 0, 0);
    for _ in 0..100_000 {
        let a = (r.f() * 0.5 + 0.5) * 1.5;
        let t = tan(a);
        let t2 = a.tan();
        if atan(t) != a { own += 1; }
        if t2.atan() != a { std_ += 1; }
        // second round: write(read(write)) stable?
        let a2 = atan(t); let t3 = tan(a2); if atan(t3) != a2 { own_fixed += 1; }
    }
    println!("atan(tan(a)) != a: dmath {own}, std {std_}; second round unstable {own_fixed} of 100000");
}
