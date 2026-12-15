//! Robust orientation predicates: floating-point filter, then Shewchuk-style staged evaluation
//! (exact products of rounded differences, first-order tail correction) and an allocation-free exact
//! fallback on fixed stack expansions (in-circle: on growable expansions). Signs are always exact.

const EPS: f64 = 1.1102230246251565e-16; // 2^-53

#[inline] fn two_sum(a: f64, b: f64) -> (f64, f64) { let s = a + b; let bv = s - a; let av = s - bv; (s, (a - av) + (b - bv)) }
#[inline] fn fast_two_sum(a: f64, b: f64) -> (f64, f64) { let s = a + b; (s, b - (s - a)) }
#[inline] fn two_prod(a: f64, b: f64) -> (f64, f64) { let p = a * b; (p, a.mul_add(b, -p)) }
#[inline] fn two_diff(a: f64, b: f64) -> [f64; 2] { let (s, e) = two_sum(a, -b); [e, s] }
#[inline] fn diff_tail(a: f64, b: f64, x: f64) -> f64 { let bv = a - x; let av = x + bv; (a - av) + (bv - b) }
/// (a1 + a0) - (b1 + b0) as a 4-term expansion
#[inline] fn two_two_diff(a1: f64, a0: f64, b1: f64, b0: f64) -> [f64; 4] {
    let (i, x0) = two_sum(a0, -b0);
    let (j, r0) = two_sum(a1, i);
    let (i2, x1) = two_sum(r0, -b1);
    let (x3, x2) = two_sum(j, i2);
    [x0, x1, x2, x3]
}

/// h = e + f (nonoverlapping expansions, increasing magnitude, zeros eliminated); returns length
fn sum(e: &[f64], f: &[f64], h: &mut [f64]) -> usize {
    let (el, fl) = (e.len(), f.len());
    if el == 0 { h[..fl].copy_from_slice(f); return fl; }
    if fl == 0 { h[..el].copy_from_slice(e); return el; }
    let take_e = |ei: usize, fi: usize| fi >= fl || (ei < el && (f[fi] > e[ei]) == (f[fi] > -e[ei]));
    let (mut ei, mut fi, mut hi) = (0, 0, 0);
    let mut q = if take_e(ei, fi) { ei += 1; e[0] } else { fi += 1; f[0] };
    while ei < el || fi < fl {
        let x = if take_e(ei, fi) { ei += 1; e[ei - 1] } else { fi += 1; f[fi - 1] };
        let (nq, hh) = two_sum(q, x);
        q = nq;
        if hh != 0.0 { h[hi] = hh; hi += 1; }
    }
    if q != 0.0 || hi == 0 { h[hi] = q; hi += 1; }
    hi
}
/// h = e * b; h.len() >= 2 e.len()
fn scale(e: &[f64], b: f64, h: &mut [f64]) -> usize {
    let (mut q, hh) = two_prod(e[0], b);
    let mut hi = 0;
    if hh != 0.0 { h[hi] = hh; hi += 1; }
    for &x in &e[1..] {
        let (p1, p0) = two_prod(x, b);
        let (s, hh) = two_sum(q, p0);
        if hh != 0.0 { h[hi] = hh; hi += 1; }
        let (nq, hh) = fast_two_sum(p1, s);
        q = nq;
        if hh != 0.0 { h[hi] = hh; hi += 1; }
    }
    if q != 0.0 || hi == 0 { h[hi] = q; hi += 1; }
    hi
}
/// h = e * f for short f
fn mul(e: &[f64], f: &[f64], h: &mut [f64]) -> usize {
    let (mut acc, mut tmp, mut part) = ([0.0; 128], [0.0; 128], [0.0; 64]);
    let mut n = 0;
    for &b in f {
        let m = scale(e, b, &mut part);
        let k = sum(&acc[..n], &part[..m], &mut tmp);
        acc[..k].copy_from_slice(&tmp[..k]);
        n = k;
    }
    h[..n].copy_from_slice(&acc[..n]);
    n
}
fn neg(e: &mut [f64]) { e.iter_mut().for_each(|x| *x = -*x); }
fn sign_of(e: &[f64]) -> i8 { let t = e[e.len() - 1]; (t > 0.0) as i8 - (t < 0.0) as i8 }
pub fn sg(x: f64) -> i8 { (x > 0.0) as i8 - (x < 0.0) as i8 }

/// exact sign of (b-a) x (c-a)
pub fn orient2d_exact(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> i8 {
    let (mut l, mut r, mut h) = ([0.0; 8], [0.0; 8], [0.0; 16]);
    let nl = mul(&two_diff(b[0], a[0]), &two_diff(c[1], a[1]), &mut l);
    let nr = mul(&two_diff(b[1], a[1]), &two_diff(c[0], a[0]), &mut r);
    neg(&mut r[..nr]);
    let n = sum(&l[..nl], &r[..nr], &mut h);
    sign_of(&h[..n])
}
/// exact sign of det[a-p; b-p; c-p]
pub fn orient3d_exact(a: [f64; 3], b: [f64; 3], c: [f64; 3], p: [f64; 3]) -> i8 {
    let d = |u: [f64; 3]| [two_diff(u[0], p[0]), two_diff(u[1], p[1]), two_diff(u[2], p[2])];
    let (da, db, dc) = (d(a), d(b), d(c));
    let minor = |u: &[[f64; 2]; 3], v: &[[f64; 2]; 3], out: &mut [f64; 16]| {
        let (mut l, mut r) = ([0.0; 8], [0.0; 8]);
        let nl = mul(&u[1], &v[2], &mut l);
        let nr = mul(&u[2], &v[1], &mut r);
        neg(&mut r[..nr]);
        sum(&l[..nl], &r[..nr], out)
    };
    let mut m = [[0.0; 16]; 3];
    let n = [minor(&db, &dc, &mut m[0]), minor(&dc, &da, &mut m[1]), minor(&da, &db, &mut m[2])];
    let mut t = [[0.0; 64]; 3];
    let k = [mul(&m[0][..n[0]], &da[0], &mut t[0]), mul(&m[1][..n[1]], &db[0], &mut t[1]), mul(&m[2][..n[2]], &dc[0], &mut t[2])];
    let (mut s12, mut s) = ([0.0; 128], [0.0; 192]);
    let n12 = sum(&t[0][..k[0]], &t[1][..k[1]], &mut s12);
    let ns = sum(&s12[..n12], &t[2][..k[2]], &mut s);
    sign_of(&s[..ns])
}

/// adaptive orient2d; returns (sign, stage that decided: 0 filter, 1 B, 2 C, 3 exact)
pub fn orient2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> (i8, u8) {
    let (acx, bcx, acy, bcy) = (a[0] - c[0], b[0] - c[0], a[1] - c[1], b[1] - c[1]);
    let (dl, dr) = (acx * bcy, acy * bcx);
    let det = dl - dr;
    let detsum = dl.abs() + dr.abs();
    if det.abs() >= (3.0 + 16.0 * EPS) * EPS * detsum { return (sg(det), 0); }
    let ((l1, l0), (r1, r0)) = (two_prod(acx, bcy), two_prod(acy, bcx));
    let bexp = two_two_diff(l1, l0, r1, r0);
    let mut det: f64 = bexp.iter().sum();
    if det.abs() >= (2.0 + 12.0 * EPS) * EPS * detsum { return (sg(det), 1); }
    let (acxt, bcxt, acyt, bcyt) = (diff_tail(a[0], c[0], acx), diff_tail(b[0], c[0], bcx), diff_tail(a[1], c[1], acy), diff_tail(b[1], c[1], bcy));
    if acxt == 0.0 && acyt == 0.0 && bcxt == 0.0 && bcyt == 0.0 { return (sg(det), 1); }
    let errc = (9.0 + 64.0 * EPS) * EPS * EPS * detsum + (3.0 + 8.0 * EPS) * EPS * det.abs();
    det += (acx * bcyt + bcy * acxt) - (acy * bcxt + bcx * acyt);
    if det.abs() >= errc { return (sg(det), 2); }
    let (mut h1, mut h2, mut h3) = ([0.0; 8], [0.0; 12], [0.0; 16]);
    let tail = |x1: f64, y1: f64, x2: f64, y2: f64| { let ((s1, s0), (t1, t0)) = (two_prod(x1, y1), two_prod(x2, y2)); two_two_diff(s1, s0, t1, t0) };
    let n1 = sum(&bexp, &tail(acxt, bcy, acyt, bcx), &mut h1);
    let n2 = sum(&h1[..n1], &tail(acx, bcyt, acy, bcxt), &mut h2);
    let n3 = sum(&h2[..n2], &tail(acxt, bcyt, acyt, bcxt), &mut h3);
    (sign_of(&h3[..n3]), 3)
}

/// adaptive orient3d; returns (sign, stage)
pub fn orient3d(a: [f64; 3], b: [f64; 3], c: [f64; 3], p: [f64; 3]) -> (i8, u8) {
    let (ax, ay, az) = (a[0] - p[0], a[1] - p[1], a[2] - p[2]);
    let (bx, by, bz) = (b[0] - p[0], b[1] - p[1], b[2] - p[2]);
    let (cx, cy, cz) = (c[0] - p[0], c[1] - p[1], c[2] - p[2]);
    let det = ax * (by * cz - bz * cy) + bx * (cy * az - cz * ay) + cx * (ay * bz - az * by);
    let perm = ((by * cz).abs() + (bz * cy).abs()) * ax.abs() + ((cy * az).abs() + (cz * ay).abs()) * bx.abs() + ((ay * bz).abs() + (az * by).abs()) * cx.abs();
    if det.abs() >= (7.0 + 56.0 * EPS) * EPS * perm { return (sg(det), 0); }
    let mn = |u1: f64, v2: f64, u2: f64, v1: f64| { let ((p1, p0), (q1, q0)) = (two_prod(u1, v2), two_prod(u2, v1)); two_two_diff(p1, p0, q1, q0) };
    let (mut s1, mut s2, mut s3) = ([0.0; 8], [0.0; 8], [0.0; 8]);
    let (k1, k2, k3) = (scale(&mn(by, cz, bz, cy), ax, &mut s1), scale(&mn(cy, az, cz, ay), bx, &mut s2), scale(&mn(ay, bz, az, by), cx, &mut s3));
    let (mut t, mut bexp) = ([0.0; 16], [0.0; 24]);
    let nt = sum(&s1[..k1], &s2[..k2], &mut t);
    let nb = sum(&t[..nt], &s3[..k3], &mut bexp);
    let mut det: f64 = bexp[..nb].iter().sum();
    if det.abs() >= (3.0 + 28.0 * EPS) * EPS * perm { return (sg(det), 1); }
    let tl = [diff_tail(a[0], p[0], ax), diff_tail(a[1], p[1], ay), diff_tail(a[2], p[2], az), diff_tail(b[0], p[0], bx), diff_tail(b[1], p[1], by), diff_tail(b[2], p[2], bz), diff_tail(c[0], p[0], cx), diff_tail(c[1], p[1], cy), diff_tail(c[2], p[2], cz)];
    if tl.iter().all(|v| *v == 0.0) { return (sg(det), 1); }
    let [axt, ayt, azt, bxt, byt, bzt, cxt, cyt, czt] = tl;
    let errc = (26.0 + 288.0 * EPS) * EPS * EPS * perm + (3.0 + 8.0 * EPS) * EPS * det.abs();
    det += (axt * (by * cz - bz * cy) + ax * ((byt * cz + by * czt) - (bzt * cy + bz * cyt)))
         + (bxt * (cy * az - cz * ay) + bx * ((cyt * az + cy * azt) - (czt * ay + cz * ayt)))
         + (cxt * (ay * bz - az * by) + cx * ((ayt * bz + ay * bzt) - (azt * by + az * byt)));
    if det.abs() >= errc { return (sg(det), 2); }
    (orient3d_exact(a, b, c, p), 3)
}

/// exact sign of the in-circle determinant: > 0 when d lies inside the circle through a, b, c (counter-clockwise).
/// On expansions in a per-thread scratch buffer (Shewchuk's bound for the full determinant is 1152 components; the
/// buffer is not cleared between calls, so a call costs only the components it uses).
pub fn incircle_exact(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> i8 {
    const N: usize = 1152;
    thread_local! { static SCRATCH: std::cell::RefCell<Vec<f64>> = const { std::cell::RefCell::new(Vec::new()) }; }
    // e * f into h, with the scratch acc and tmp (each N long) and part (128)
    fn prod(e: &[f64], f: &[f64], h: &mut [f64], acc: &mut [f64], tmp: &mut [f64], part: &mut [f64]) -> usize {
        let mut n = 0;
        for &x in f {
            let m = scale(e, x, part);
            let k = sum(&acc[..n], &part[..m], tmp);
            acc[..k].copy_from_slice(&tmp[..k]);
            n = k;
        }
        h[..n].copy_from_slice(&acc[..n]);
        n
    }
    let (ax, ay, bx, by, cx, cy) = (two_diff(a[0], d[0]), two_diff(a[1], d[1]), two_diff(b[0], d[0]), two_diff(b[1], d[1]), two_diff(c[0], d[0]), two_diff(c[1], d[1]));
    // lift = x^2 + y^2 and minor = x1 y2 - y1 x2 (a few dozen components)
    let lift = |x: &[f64; 2], y: &[f64; 2], out: &mut [f64; 16]| { let (mut p, mut q) = ([0.0; 8], [0.0; 8]); let (np, nq) = (mul(x, x, &mut p), mul(y, y, &mut q)); sum(&p[..np], &q[..nq], out) };
    let minor = |x1: &[f64; 2], y1: &[f64; 2], x2: &[f64; 2], y2: &[f64; 2], out: &mut [f64; 16]| { let (mut p, mut q) = ([0.0; 8], [0.0; 8]); let (np, nq) = (mul(x1, y2, &mut p), mul(y1, x2, &mut q)); neg(&mut q[..nq]); sum(&p[..np], &q[..nq], out) };
    SCRATCH.with(|sc| {
        let mut sc = sc.borrow_mut();
        if sc.len() < 8 * N + 128 { sc.resize(8 * N + 128, 0.0); }
        let (t0, r) = sc.split_at_mut(N);
        let (t1, r) = r.split_at_mut(N);
        let (t2, r) = r.split_at_mut(N);
        let (acc, r) = r.split_at_mut(N);
        let (tmp, r) = r.split_at_mut(N);
        let (s01, r) = r.split_at_mut(N);
        let (all, part) = r.split_at_mut(N);
        let (mut l, mut m) = ([0.0; 16], [0.0; 16]);
        let nl = lift(&ax, &ay, &mut l); let nm = minor(&bx, &by, &cx, &cy, &mut m);
        let n0 = prod(&l[..nl], &m[..nm], t0, acc, tmp, part);
        let nl = lift(&bx, &by, &mut l); let nm = minor(&cx, &cy, &ax, &ay, &mut m);
        let n1 = prod(&l[..nl], &m[..nm], t1, acc, tmp, part);
        let nl = lift(&cx, &cy, &mut l); let nm = minor(&ax, &ay, &bx, &by, &mut m);
        let n2 = prod(&l[..nl], &m[..nm], t2, acc, tmp, part);
        let n01 = sum(&t0[..n0], &t1[..n1], s01);
        let n = sum(&s01[..n01], &t2[..n2], all);
        sign_of(&all[..n])
    })
}

/// adaptive in-circle (Shewchuk's first-stage bound, then exact); returns (sign, stage: 0 filter, 3 exact)
pub fn incircle(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> (i8, u8) {
    let (adx, ady, bdx, bdy, cdx, cdy) = (a[0] - d[0], a[1] - d[1], b[0] - d[0], b[1] - d[1], c[0] - d[0], c[1] - d[1]);
    let (al, bl, cl) = (adx * adx + ady * ady, bdx * bdx + bdy * bdy, cdx * cdx + cdy * cdy);
    let det = al * (bdx * cdy - cdx * bdy) + bl * (cdx * ady - adx * cdy) + cl * (adx * bdy - bdx * ady);
    let perm = ((bdx * cdy).abs() + (cdx * bdy).abs()) * al + ((cdx * ady).abs() + (adx * cdy).abs()) * bl + ((adx * bdy).abs() + (bdx * ady).abs()) * cl;
    if det.abs() > (10.0 + 96.0 * EPS) * EPS * perm { return (sg(det), 0); }
    if let Some(s) = incircle_rounded(adx, ady, bdx, bdy, cdx, cdy, perm, [diff_tail(a[0], d[0], adx), diff_tail(a[1], d[1], ady), diff_tail(b[0], d[0], bdx), diff_tail(b[1], d[1], bdy), diff_tail(c[0], d[0], cdx), diff_tail(c[1], d[1], cdy)]) { return (s, 1); }
    (incircle_exact(a, b, c, d), 3)
}

/// Stage B of Shewchuk's adaptive in-circle: the determinant of the rounded differences, exact on fixed stack
/// expansions. Its sign is the answer when every difference was exact (`tails` all zero: regular meshes, where the
/// exact stage is hit constantly) or when it clears the stage's error bound; None sends the caller to the exact stage.
#[allow(clippy::too_many_arguments)]
fn incircle_rounded(adx: f64, ady: f64, bdx: f64, bdy: f64, cdx: f64, cdy: f64, perm: f64, tails: [f64; 6]) -> Option<i8> {
    let minor = |x1: f64, y1: f64, x2: f64, y2: f64| { let ((p1, p0), (q1, q0)) = (two_prod(x1, y2), two_prod(x2, y1)); two_two_diff(p1, p0, q1, q0) };
    // lift(p) * minor = px (px minor) + py (py minor)
    let term = |m: &[f64; 4], px: f64, py: f64, out: &mut [f64; 32]| {
        let (mut t1, mut t2, mut u1, mut u2) = ([0.0; 8], [0.0; 16], [0.0; 8], [0.0; 16]);
        let n1 = scale(m, px, &mut t1);
        let n2 = scale(&t1[..n1], px, &mut t2);
        let m1 = scale(m, py, &mut u1);
        let m2 = scale(&u1[..m1], py, &mut u2);
        sum(&t2[..n2], &u2[..m2], out)
    };
    let (mut a, mut b, mut c) = ([0.0; 32], [0.0; 32], [0.0; 32]);
    let (na, nb, nc) = (term(&minor(bdx, bdy, cdx, cdy), adx, ady, &mut a), term(&minor(cdx, cdy, adx, ady), bdx, bdy, &mut b), term(&minor(adx, ady, bdx, bdy), cdx, cdy, &mut c));
    let (mut ab, mut abc) = ([0.0; 64], [0.0; 96]);
    let nab = sum(&a[..na], &b[..nb], &mut ab);
    let n = sum(&ab[..nab], &c[..nc], &mut abc);
    let det: f64 = abc[..n].iter().sum();
    if tails.iter().all(|t| *t == 0.0) || det.abs() >= (4.0 + 48.0 * EPS) * EPS * perm { Some(sign_of(&abc[..n])) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kcore::dmath::Det;
    struct Rng(u64);
    impl Rng { fn f(&mut self) -> f64 { self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15); let mut z = self.0; z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9); z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB); ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64 } }
    // reference: the growable expansion arithmetic (independent of the fixed-buffer stages under test)
    // growable expansion arithmetic (simple and obviously exact)
    fn grow(e: &[f64], b: f64) -> Vec<f64> { let mut q = b; let mut h = vec![]; for &x in e { let (s, er) = two_sum(q, x); if er != 0.0 { h.push(er); } q = s; } h.push(q); h }
    fn add(e: &[f64], f: &[f64]) -> Vec<f64> { f.iter().fold(e.to_vec(), |r, &x| grow(&r, x)) }
    fn mulv(e: &[f64], f: &[f64]) -> Vec<f64> { let mut r = vec![]; for &b in f { let mut s = vec![]; for &x in e { let (p, er) = two_prod(x, b); s = grow(&s, er); s = grow(&s, p); } r = add(&r, &s); } r }
    fn sgn(e: &[f64]) -> i8 { e.iter().rev().find(|x| **x != 0.0).map_or(0, |x| sg(*x)) }

    fn incircle_reference(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> i8 {
        let df = |p: [f64; 2]| (two_diff(p[0], d[0]).to_vec(), two_diff(p[1], d[1]).to_vec());
        let ((ax, ay), (bx, by), (cx, cy)) = (df(a), df(b), df(c));
        let lift = |x: &[f64], y: &[f64]| add(&mulv(x, x), &mulv(y, y));
        let minor = |x1: &[f64], y1: &[f64], x2: &[f64], y2: &[f64]| { let r: Vec<f64> = mulv(y1, x2).iter().map(|v| -v).collect(); add(&mulv(x1, y2), &r) };
        let t = [mulv(&lift(&ax, &ay), &minor(&bx, &by, &cx, &cy)), mulv(&lift(&bx, &by), &minor(&cx, &cy, &ax, &ay)), mulv(&lift(&cx, &cy), &minor(&ax, &ay, &bx, &by))];
        sgn(&add(&add(&t[0], &t[1]), &t[2]))
    }
    fn d(a: f64, b: f64) -> Vec<f64> { two_diff(a, b).to_vec() }
    fn ref2(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> i8 { let r: Vec<f64> = mulv(&d(b[1], a[1]), &d(c[0], a[0])).iter().map(|x| -x).collect(); sgn(&add(&mulv(&d(b[0], a[0]), &d(c[1], a[1])), &r)) }
    #[test]
    fn orient2d_matches_reference_on_near_degenerate_input() {
        let mut r = Rng(1);
        for _ in 0..200_000 {
            let (a, b, t) = ([r.f(), r.f()], [r.f(), r.f()], r.f());
            let c = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
            let want = ref2(a, b, c);
            assert_eq!(orient2d_exact(a, b, c), want);
            assert_eq!(orient2d(a, b, c).0, want);
        }
    }
    #[test]
    fn orient3d_adaptive_matches_exact() {
        let mut r = Rng(2);
        for _ in 0..50_000 {
            let (a, b, c) = ([r.f(), r.f(), r.f()], [r.f(), r.f(), r.f()], [r.f(), r.f(), r.f()]);
            let (s, t) = (r.f(), r.f());
            let p = [0, 1, 2].map(|k| a[k] + s * (b[k] - a[k]) + t * (c[k] - a[k]));
            assert_eq!(orient3d(a, b, c, p).0, orient3d_exact(a, b, c, p));
        }
    }
    #[test]
    fn incircle_matches_exact_near_cocircular() {
        let mut r = Rng(3);
        for _ in 0..50_000 {
            // three points on a circle and a fourth on it (rounded), inside or outside by a few ulps
            let (cx, cy, rad) = (r.f(), r.f(), 0.1 + r.f());
            let p = |t: f64| [cx + rad * (t * std::f64::consts::TAU).dcos(), cy + rad * (t * std::f64::consts::TAU).dsin()];
            let mut t = [r.f(), r.f(), r.f()];
            t.sort_by(f64::total_cmp);
            let (a, b, c, d) = (p(t[0]), p(t[1]), p(t[2]), p(r.f()));
            let e = incircle_reference(a, b, c, d);
            assert_eq!(incircle_exact(a, b, c, d), e);
            assert_eq!(incircle(a, b, c, d).0, e);
            // far inside and far outside agree with the plain determinant
            assert_eq!(incircle(a, b, c, [cx, cy]).0, 1);
            assert_eq!(incircle(a, b, c, [cx + 3.0 * rad, cy]).0, -1);
        }
    }
    /// lattice points (rectangles are cocircular) and their neighbours: the staged answer is the exact one
    #[test]
    fn incircle_on_a_lattice_matches_exact() {
        let mut r = Rng(4);
        for _ in 0..20_000 {
            let h = [0.1, 0.3, 1.0 / 3.0, std::f64::consts::FRAC_1_SQRT_2][(r.f() * 4.0) as usize];
            let (x0, y0) = ((r.f() * 100.0).floor() * h, (r.f() * 100.0).floor() * h);
            let (w, hh) = (1.0 + (r.f() * 5.0).floor(), 1.0 + (r.f() * 5.0).floor());
            let p = |i: f64, j: f64| [x0 + i * h, y0 + j * h];
            // a, b, c counter-clockwise corners of a rectangle; d its fourth corner, or a corner moved by one step
            let (a, b, c) = (p(0.0, 0.0), p(w, 0.0), p(w, hh));
            let dj = (r.f() * 3.0).floor() - 1.0;
            let d = p(0.0, hh + dj);
            assert_eq!(incircle_exact(a, b, c, d), incircle_reference(a, b, c, d));
            assert_eq!(incircle(a, b, c, d).0, incircle_reference(a, b, c, d));
        }
    }
}
