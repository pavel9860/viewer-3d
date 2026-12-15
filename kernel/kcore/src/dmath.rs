//! Deterministic transcendental functions: only IEEE add/sub/mul/div/sqrt and bit moves, so native and wasm32
//! give the same bits (the platform `sin`, `atan2`, ... differ between glibc and the WASM libm). fdlibm algorithms;
//! accuracy about 1 ulp. Use through the `Det` trait: `x.dsin()`, `y.datan2(x)`.
// The fdlibm constants are kept as published so the bits stay identical on native and wasm32; the std consts are not
// guaranteed to print the same digits, and `excessive_precision` literals round to the same f64 anyway.
#![allow(clippy::approx_constant, clippy::excessive_precision)]
use crate::{own_sin, own_sqrt};

const TAU: f64 = 6.283_185_307_179_586;

/// (sin x, cos x); large arguments are first brought below 1e5 by whole turns
pub fn sin_cos(x: f64) -> (f64, f64) {
    let x = if x.abs() > 1e5 { x - ((x / TAU) as i64 as f64) * TAU } else { x };
    (own_sin(x), crate::own_cos(x))
}

/// tan: sin / cos, then one Newton step on atan(t) = x (first order: t += (x - atan t)(1 + t^2)), so that atan(tan x) == x
/// for nearly every x (the quotient alone is off by 1-2 ulp and breaks write-read-write stability of STEP cones)
pub fn tan(x: f64) -> f64 {
    let (s, c) = sin_cos(x);
    let t = s / c;
    if !t.is_finite() || t.abs() > 1e8 { return t; }
    t + (x - atan(t)) * (1.0 + t * t)
}

pub fn atan(x: f64) -> f64 {
    const HI: [f64; 4] = [4.636_476_090_008_061e-1, 7.853_981_633_974_483e-1, 9.827_937_232_473_290e-1, 1.570_796_326_794_896_6];
    const LO: [f64; 4] = [2.269_877_745_296_168_7e-17, 3.061_616_997_868_383e-17, 1.390_331_103_123_099_8e-17, 6.123_233_995_736_766e-17];
    const A: [f64; 11] = [3.333_333_333_333_293e-1, -1.999_999_999_987_648_3e-1, 1.428_571_427_250_346_6e-1, -1.111_111_040_546_235_6e-1, 9.090_887_133_436_507e-2, -7.691_876_205_044_83e-2, 6.661_073_137_387_531e-2, -5.833_570_133_790_573e-2, 4.976_877_994_615_932e-2, -3.653_157_274_421_691_5e-2, 1.628_582_011_536_578_2e-2];
    if x.is_nan() { return x; }
    let neg = x < 0.0;
    let mut a = x.abs();
    if a >= 66e9 { let r = HI[3] + LO[3]; return if neg { -r } else { r }; }
    let id: i32;
    if a < 0.4375 { id = -1; }
    else if a < 1.1875 { if a < 0.6875 { id = 0; a = (2.0 * a - 1.0) / (2.0 + a); } else { id = 1; a = (a - 1.0) / (a + 1.0); } }
    else if a < 2.4375 { id = 2; a = (a - 1.5) / (1.0 + 1.5 * a); }
    else { id = 3; a = -1.0 / a; }
    let z = a * a;
    let w = z * z;
    let s1 = z * (A[0] + w * (A[2] + w * (A[4] + w * (A[6] + w * (A[8] + w * A[10])))));
    let s2 = w * (A[1] + w * (A[3] + w * (A[5] + w * (A[7] + w * A[9]))));
    let r = if id < 0 { a - a * (s1 + s2) } else { let i = id as usize; HI[i] - ((a * (s1 + s2) - LO[i]) - a) };
    if neg { -r } else { r }
}

pub fn atan2(y: f64, x: f64) -> f64 {
    use core::f64::consts::{FRAC_PI_2, PI};
    if x.is_nan() || y.is_nan() { return f64::NAN; }
    if y == 0.0 { return if x.is_sign_negative() { if y.is_sign_negative() { -PI } else { PI } } else { y }; }
    if x == 0.0 { return if y < 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 }; }
    let t = atan(y / x);
    if x > 0.0 { t } else if y < 0.0 { t - PI } else { t + PI }
}

pub fn hypot(x: f64, y: f64) -> f64 {
    let (a, b) = (x.abs(), y.abs());
    let (m, n) = if a > b { (a, b) } else { (b, a) };
    if m == 0.0 || !m.is_finite() { return m; }
    let r = n / m;
    m * own_sqrt(1.0 + r * r)
}

pub fn asin(x: f64) -> f64 { atan2(x, own_sqrt((1.0 - x) * (1.0 + x))) }
pub fn acos(x: f64) -> f64 { atan2(own_sqrt((1.0 - x) * (1.0 + x)), x) }

pub fn exp(x: f64) -> f64 {
    const LN2_HI: f64 = 6.931_471_803_691_238e-1;
    const LN2_LO: f64 = 1.908_214_929_270_587_7e-10;
    const INV_LN2: f64 = 1.442_695_040_888_963_4;
    if x.is_nan() { return x; }
    if x > 709.7 { return f64::INFINITY; }
    if x < -745.0 { return 0.0; }
    let k = (x * INV_LN2 + if x >= 0.0 { 0.5 } else { -0.5 }) as i64;
    let kf = k as f64;
    let hi = x - kf * LN2_HI;
    let lo = kf * LN2_LO;
    let r = hi - lo;
    let t = r * r;
    let c = r - t * (1.666_666_666_666_660_2e-1 + t * (-2.777_777_777_701_559_3e-3 + t * (6.613_756_321_437_934e-5 + t * (-1.653_390_220_546_525_2e-6 + t * 4.138_136_797_057_238e-8))));
    let y = 1.0 - ((lo - (r * c) / (2.0 - c)) - hi);
    // y * 2^k in two steps so subnormal and near-overflow results stay exact enough
    let h = k / 2;
    y * f64::from_bits(((1023 + h) as u64) << 52) * f64::from_bits(((1023 + k - h) as u64) << 52)
}

/// natural log: x = 2^k * m, m in [sqrt(1/2), sqrt 2); ln m = 2 atanh(z), z = (m - 1) / (m + 1), by its series
pub fn ln(x: f64) -> f64 {
    const LN2: f64 = core::f64::consts::LN_2;
    if x.is_nan() || x < 0.0 { return f64::NAN; }
    if x == 0.0 { return f64::NEG_INFINITY; }
    if x == f64::INFINITY { return x; }
    let mut bits = x.to_bits();
    let mut k = 0i64;
    if (bits >> 52) == 0 { let y = x * 18014398509481984.0; bits = y.to_bits(); k = -54; }  // subnormal: scale by 2^54
    k += ((bits >> 52) & 0x7ff) as i64 - 1023;
    let mut m = f64::from_bits((bits & 0x000f_ffff_ffff_ffff) | 0x3ff0_0000_0000_0000);
    if m > core::f64::consts::SQRT_2 { m *= 0.5; k += 1; }
    let z = (m - 1.0) / (m + 1.0);
    let w = z * z;
    let mut p = 1.0 / 23.0;
    let mut d = 21.0;
    while d >= 1.0 { p = p * w + 1.0 / d; d -= 2.0; }
    k as f64 * LN2 + 2.0 * z * p
}
/// ln(1 + t) without losing the low bits of t (Goldberg's correction)
fn ln1p(t: f64) -> f64 { let u = 1.0 + t; if u == 1.0 { t } else { ln(u) * (t / (u - 1.0)) } }
pub fn asinh(x: f64) -> f64 {
    let a = x.abs();
    let r = if a > 1e8 { ln(a) + core::f64::consts::LN_2 } else { ln1p(a + a * a / (1.0 + own_sqrt(1.0 + a * a))) };
    if x < 0.0 { -r } else { r }
}

pub fn sinh(x: f64) -> f64 { let e = exp(x.abs()); let r = if x.abs() < 1e-5 { x.abs() * (1.0 + x * x / 6.0) } else { 0.5 * (e - 1.0 / e) }; if x < 0.0 { -r } else { r } }
pub fn cosh(x: f64) -> f64 { let e = exp(x.abs()); 0.5 * (e + 1.0 / e) }

/// the deterministic versions as methods (`dsin`, ...), named apart so they cannot be confused with the platform's
pub trait Det: Sized + Copy {
    fn dsin(self) -> Self; fn dcos(self) -> Self; fn dsin_cos(self) -> (Self, Self); fn dtan(self) -> Self;
    fn datan(self) -> Self; fn datan2(self, x: Self) -> Self; fn dasin(self) -> Self; fn dacos(self) -> Self;
    fn dhypot(self, y: Self) -> Self; fn dsinh(self) -> Self; fn dcosh(self) -> Self; fn dasinh(self) -> Self; fn dln(self) -> Self;
}
impl Det for f64 {
    fn dsin(self) -> f64 { sin_cos(self).0 }
    fn dcos(self) -> f64 { sin_cos(self).1 }
    fn dsin_cos(self) -> (f64, f64) { sin_cos(self) }
    fn dtan(self) -> f64 { tan(self) }
    fn datan(self) -> f64 { atan(self) }
    fn datan2(self, x: f64) -> f64 { atan2(self, x) }
    fn dasin(self) -> f64 { asin(self) }
    fn dacos(self) -> f64 { acos(self) }
    fn dhypot(self, y: f64) -> f64 { hypot(self, y) }
    fn dsinh(self) -> f64 { sinh(self) }
    fn dcosh(self) -> f64 { cosh(self) }
    fn dasinh(self) -> f64 { asinh(self) }
    fn dln(self) -> f64 { ln(self) }
}
