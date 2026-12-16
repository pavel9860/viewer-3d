//! NURBS curves/surfaces, extrusion and revolution surfaces, with derivatives up to order 2.
use kcore::dmath::Det;
use crate::geom::*;
use std::f64::consts::PI;

pub fn span(n: usize, p: usize, u: f64, k: &[f64]) -> usize {
    if u >= k[n + 1] { return n; }
    if u <= k[p] { return p; }
    let (mut lo, mut hi) = (p, n + 1);
    let mut mid = (lo + hi) / 2;
    while u < k[mid] || u >= k[mid + 1] { if u < k[mid] { hi = mid; } else { lo = mid; } mid = (lo + hi) / 2; }
    mid
}
/// largest supported degree
pub const MAXP: usize = 15;
/// triangular table of the basis functions of degrees 0..=p at `u` (The NURBS Book, A2.2 / A2.3 `ndu`); the
/// order-0 basis is its last column. `N` > p: the table is sized to the degree class (most surfaces are cubic: a
/// 16 x 16 table cleared per call cost more than the evaluation)
fn basis_table<const N: usize>(i: usize, u: f64, p: usize, k: &[f64]) -> [[f64; N]; N] {
    assert!(p < N, "B-spline degree {p} > {MAXP}");
    let mut ndu = [[0.0; N]; N];
    let (mut left, mut right) = ([0.0; N], [0.0; N]);
    ndu[0][0] = 1.0;
    for j in 1..=p {
        left[j] = u - k[i + 1 - j]; right[j] = k[i + j] - u;
        let mut saved = 0.0;
        for r in 0..j { ndu[j][r] = right[r + 1] + left[j - r]; let t = if ndu[j][r] != 0.0 { ndu[r][j - 1] / ndu[j][r] } else { 0.0 }; ndu[r][j] = saved + right[r + 1] * t; saved = left[j - r] * t; }
        ndu[j][j] = saved;
    }
    ndu
}
/// order-0 basis functions only; entries 0..=p equal `ders(..)[0]`
pub fn basis(i: usize, u: f64, p: usize, k: &[f64]) -> [f64; MAXP + 1] {
    fn go<const N: usize>(i: usize, u: f64, p: usize, k: &[f64]) -> [f64; MAXP + 1] {
        let ndu = basis_table::<N>(i, u, p, k);
        std::array::from_fn(|j| if j <= p { ndu[j][p] } else { 0.0 })
    }
    if p < 4 { go::<4>(i, u, p, k) } else if p < 8 { go::<8>(i, u, p, k) } else { go::<{ MAXP + 1 }>(i, u, p, k) }
}
/// basis functions and their derivatives up to order `nd` (<= 2, and <= p), The NURBS Book A2.3, allocation-free;
/// entries 0..=p of each row
pub fn ders_to(i: usize, u: f64, p: usize, k: &[f64], nd: usize) -> [[f64; MAXP + 1]; 3] {
    fn go<const N: usize>(i: usize, u: f64, p: usize, k: &[f64], nd: usize) -> [[f64; MAXP + 1]; 3] {
        let ndu = basis_table::<N>(i, u, p, k);
        let nd = nd.min(p);
        let mut out = [[0.0; MAXP + 1]; 3];
        for j in 0..=p { out[0][j] = ndu[j][p]; }
        let mut a = [[0.0; N]; 2];
        for r in 0..=p {
            let (mut s1, mut s2) = (0, 1);
            a[0][0] = 1.0;
            for kk in 1..=nd {
                let mut d = 0.0;
                let rk = r as isize - kk as isize;
                let pk = p - kk;
                if r >= kk { a[s2][0] = a[s1][0] / ndu[pk + 1][rk as usize]; d = a[s2][0] * ndu[rk as usize][pk]; }
                let j1 = if rk >= -1 { 1 } else { (-rk) as usize };
                let j2 = if (r as isize - 1) <= pk as isize { kk - 1 } else { p - r };
                for j in j1..=j2 { let idx = (rk + j as isize) as usize; a[s2][j] = (a[s1][j] - a[s1][j - 1]) / ndu[pk + 1][idx]; d += a[s2][j] * ndu[idx][pk]; }
                if r <= pk { a[s2][kk] = -a[s1][kk - 1] / ndu[pk + 1][r]; d += a[s2][kk] * ndu[r][pk]; }
                out[kk][r] = d;
                std::mem::swap(&mut s1, &mut s2);
            }
        }
        let mut f = p as f64;
        #[allow(clippy::needless_range_loop)] for kk in 1..=nd { #[allow(clippy::needless_range_loop)] for j in 0..=p { out[kk][j] *= f; } f *= (p - kk) as f64; }
        out
    }
    if p < 4 { go::<4>(i, u, p, k, nd) } else if p < 8 { go::<8>(i, u, p, k, nd) } else { go::<{ MAXP + 1 }>(i, u, p, k, nd) }
}
/// basis functions and their derivatives up to order 2
pub fn ders(i: usize, u: f64, p: usize, k: &[f64]) -> [[f64; MAXP + 1]; 3] { ders_to(i, u, p, k, 2) }

/// rational B-spline surface, control points homogeneous (wx, wy, wz, w)
pub struct BspS { pub pu: usize, pub pv: usize, pub ku: Vec<f64>, pub kv: Vec<f64>, pub cp: Vec<Vec<[f64; 4]>> }
impl Surf for BspS {
    fn ev1(&self, u: f64, v: f64) -> D2 {
        let d = self.dom();
        let (u, v) = (u.clamp(d[0], d[1]), v.clamp(d[2], d[3]));
        let (nu, nv) = (self.cp.len() - 1, self.cp[0].len() - 1);
        let (su, sv) = (span(nu, self.pu, u, &self.ku), span(nv, self.pv, v, &self.kv));
        let (bu, bv) = (ders_to(su, u, self.pu, &self.ku, 1), ders_to(sv, v, self.pv, &self.kv, 1));
        let mut a = [[0.0; 4]; 3];
        for i in 0..=self.pu { for j in 0..=self.pv {
            let c = self.cp[su - self.pu + i][sv - self.pv + j];
            let w = [bu[0][i] * bv[0][j], bu[1][i] * bv[0][j], bu[0][i] * bv[1][j]];
            for q in 0..3 { for k in 0..4 { a[q][k] += w[q] * c[k]; } }
        } }
        let g = |x: [f64; 4]| [x[0], x[1], x[2]];
        let w = a[0][3];
        let p = mulv(g(a[0]), 1.0 / w);
        let su_ = mulv(sub(g(a[1]), mulv(p, a[1][3])), 1.0 / w);
        let sv_ = mulv(sub(g(a[2]), mulv(p, a[2][3])), 1.0 / w);
        D2 { p, u: su_, v: sv_, uu: [0.0; 3], uv: [0.0; 3], vv: [0.0; 3] }
    }
    fn point(&self, u: f64, v: f64) -> V {
        let d = self.dom();
        let (u, v) = (u.clamp(d[0], d[1]), v.clamp(d[2], d[3]));
        let (nu, nv) = (self.cp.len() - 1, self.cp[0].len() - 1);
        let (su, sv) = (span(nu, self.pu, u, &self.ku), span(nv, self.pv, v, &self.kv));
        let (bu, bv) = (basis(su, u, self.pu, &self.ku), basis(sv, v, self.pv, &self.kv));
        let mut a = [0.0; 4];
        for i in 0..=self.pu { for j in 0..=self.pv {
            let (w, c) = (bu[i] * bv[j], self.cp[su - self.pu + i][sv - self.pv + j]);
            for k in 0..4 { a[k] += w * c[k]; }
        } }
        [a[0] / a[3], a[1] / a[3], a[2] / a[3]]
    }
    /// the basis of each u and each v once: the same sums as `point`
    fn grid(&self, us: &[f64], vs: &[f64]) -> Vec<V> {
        let d = self.dom();
        let (nu, nv) = (self.cp.len() - 1, self.cp[0].len() - 1);
        let bases = |t: &[f64], lo: f64, hi: f64, n: usize, p: usize, k: &[f64]| t.iter().map(|&x| { let x = x.clamp(lo, hi); let s = span(n, p, x, k); (s, basis(s, x, p, k)) }).collect::<Vec<_>>();
        let (bu, bv) = (bases(us, d[0], d[1], nu, self.pu, &self.ku), bases(vs, d[2], d[3], nv, self.pv, &self.kv));
        let mut out = Vec::with_capacity(us.len() * vs.len());
        for (su, cu) in &bu { for (sv, cv) in &bv {
            let mut a = [0.0; 4];
            for i in 0..=self.pu { for j in 0..=self.pv {
                let (w, c) = (cu[i] * cv[j], self.cp[su - self.pu + i][sv - self.pv + j]);
                for k in 0..4 { a[k] += w * c[k]; }
            } }
            out.push([a[0] / a[3], a[1] / a[3], a[2] / a[3]]);
        } }
        out
    }
    fn ev(&self, u: f64, v: f64) -> D2 {
        // defined on its knot range only: evaluate at the clamped parameter
        let d = self.dom();
        let (u, v) = (u.clamp(d[0], d[1]), v.clamp(d[2], d[3]));
        let (nu, nv) = (self.cp.len() - 1, self.cp[0].len() - 1);
        let (su, sv) = (span(nu, self.pu, u, &self.ku), span(nv, self.pv, v, &self.kv));
        let (bu, bv) = (ders(su, u, self.pu, &self.ku), ders(sv, v, self.pv, &self.kv));
        let mut a = [[[0.0; 4]; 3]; 3];
        for i in 0..=self.pu { for j in 0..=self.pv {
            let c = self.cp[su - self.pu + i][sv - self.pv + j];
            for du in 0..3 { for dv in 0..3 - du { let w = bu[du][i] * bv[dv][j]; for k in 0..4 { a[du][dv][k] += w * c[k]; } } }
        } }
        let g = |x: [f64; 4]| [x[0], x[1], x[2]];
        let w = a[0][0][3];
        let p = mulv(g(a[0][0]), 1.0 / w);
        let su_ = mulv(sub(g(a[1][0]), mulv(p, a[1][0][3])), 1.0 / w);
        let sv_ = mulv(sub(g(a[0][1]), mulv(p, a[0][1][3])), 1.0 / w);
        let suu = mulv(sub(sub(g(a[2][0]), mulv(su_, 2.0 * a[1][0][3])), mulv(p, a[2][0][3])), 1.0 / w);
        let svv = mulv(sub(sub(g(a[0][2]), mulv(sv_, 2.0 * a[0][1][3])), mulv(p, a[0][2][3])), 1.0 / w);
        let suv = mulv(sub(sub(sub(g(a[1][1]), mulv(su_, a[0][1][3])), mulv(sv_, a[1][0][3])), mulv(p, a[1][1][3])), 1.0 / w);
        D2 { p, u: su_, v: sv_, uu: suu, uv: suv, vv: svv }
    }
    fn dom(&self) -> [f64; 4] { [self.ku[self.pu], self.ku[self.ku.len() - 1 - self.pu], self.kv[self.pv], self.kv[self.kv.len() - 1 - self.pv]] }
    fn uv_of(&self, p: V) -> [f64; 2] { uv_newton(self, p) }
    fn cells(&self) -> [usize; 2] { let n = |k: &[f64], p: usize| (4 * k[p..k.len() - p].windows(2).filter(|w| w[1] > w[0]).count()).clamp(24, 96); [n(&self.ku, self.pu), n(&self.kv, self.pv)] }
    fn kind(&self) -> SurfKind<'_> { SurfKind::Bspline(self) }
}

/// curve with first and second derivative
pub trait Crv: Send + Sync {
    fn ev(&self, t: f64) -> (V, V, V);
    fn range(&self) -> (f64, f64);
    /// the point of `ev(t)`, without derivatives
    fn point(&self, t: f64) -> V { self.ev(t).0 }
    /// number of smooth pieces of the parameter range (sampling density hint)
    fn spans(&self) -> usize { 1 }
    fn periodic(&self) -> bool { false }
    /// closed-form parameter of the closest point, where one exists
    fn param_of(&self, _p: V) -> Option<f64> { None }
    /// parameters that must appear in any tessellation of [t0, t1] (polyline breakpoints)
    fn breaks(&self, _t0: f64, _t1: f64) -> Option<Vec<f64>> { None }
    /// the curve in closed form, for exact constructions (a line, or a conic c + a cos t x + b sin t y)
    fn form(&self) -> Option<Form> { None }
    /// the tangent is continuous along the whole curve (false for a polyline: its tangent jumps at every vertex)
    fn smooth(&self) -> bool { true }
    /// what the curve is, for writers (no default: a new curve states its form, or `Opaque`)
    fn kind(&self) -> CrvKind<'_>;
}
/// closed form of a curve for the writers; parameters are the curve's own
pub enum CrvKind<'a> {
    /// a line or a conic
    Form(Form),
    Bspline(&'a BspC),
    /// the polyline's points, `t` the arc length
    Polyline(&'a PolyC),
    /// `c` after the rigid motion p -> R p + t
    Placed { c: &'a dyn Crv, r: &'a [V; 3], t: V },
    /// no closed form: a writer fits a spline and reports the deviation
    Opaque,
}
/// closed form of a curve: `Line` p = o + t d, `Conic` p = c + a cos t x + b sin t y (x, y unit, as in `ConicC`)
#[derive(Clone, Copy, Debug)]
pub enum Form { Line { o: V, d: V }, Conic { c: V, x: V, y: V, a: f64, b: f64 } }

/// rigid placement of any curve: p' = R p + t (R given by rows, orthonormal)
pub struct MovedC<C: Crv> { pub c: C, pub r: [V; 3], pub t: V }
impl<C: Crv> Crv for MovedC<C> {
    fn ev(&self, t: f64) -> (V, V, V) { let (p, d, dd) = self.c.ev(t); (addv(rot(&self.r, p), self.t), rot(&self.r, d), rot(&self.r, dd)) }
    fn point(&self, t: f64) -> V { addv(rot(&self.r, self.c.point(t)), self.t) }
    fn range(&self) -> (f64, f64) { self.c.range() }
    fn spans(&self) -> usize { self.c.spans() }
    fn periodic(&self) -> bool { self.c.periodic() }
    fn param_of(&self, p: V) -> Option<f64> { self.c.param_of(rot_inv(&self.r, self.t, p)) }
    fn breaks(&self, t0: f64, t1: f64) -> Option<Vec<f64>> { self.c.breaks(t0, t1) }
    fn smooth(&self) -> bool { self.c.smooth() }
    fn kind(&self) -> CrvKind<'_> { CrvKind::Placed { c: &self.c, r: &self.r, t: self.t } }
    fn form(&self) -> Option<Form> {
        let (p, v) = (|q: V| addv(rot(&self.r, q), self.t), |q: V| rot(&self.r, q));
        Some(match self.c.form()? { Form::Line { o, d } => Form::Line { o: p(o), d: v(d) }, Form::Conic { c, x, y, a, b } => Form::Conic { c: p(c), x: v(x), y: v(y), a, b } })
    }
}
/// a shared curve used where an owned one is expected
impl Crv for std::sync::Arc<dyn Crv> {
    fn ev(&self, t: f64) -> (V, V, V) { (**self).ev(t) }
    fn point(&self, t: f64) -> V { (**self).point(t) }
    fn range(&self) -> (f64, f64) { (**self).range() }
    fn spans(&self) -> usize { (**self).spans() }
    fn periodic(&self) -> bool { (**self).periodic() }
    fn param_of(&self, p: V) -> Option<f64> { (**self).param_of(p) }
    fn breaks(&self, t0: f64, t1: f64) -> Option<Vec<f64>> { (**self).breaks(t0, t1) }
    fn form(&self) -> Option<Form> { (**self).form() }
    fn smooth(&self) -> bool { (**self).smooth() }
    fn kind(&self) -> CrvKind<'_> { (**self).kind() }
}

/// tessellation parameters of [t0, t1] (either direction): the curve's own breakpoints, else bisection of
/// 4 spans until each chord is within `sag` of the curve at its midpoint
pub fn tess(c: &dyn Crv, t0: f64, t1: f64, sag: f64) -> Vec<f64> {
    if let Some(b) = c.breaks(t0, t1) { return b; }
    fn rec(c: &dyn Crv, a: (f64, V), b: (f64, V), sag: f64, depth: u32, out: &mut Vec<f64>) {
        let tm = 0.5 * (a.0 + b.0);
        let pm = c.point(tm);
        if depth < 12 && norm(sub(pm, mulv(addv(a.1, b.1), 0.5))) > sag {
            rec(c, a, (tm, pm), sag, depth + 1, out);
            rec(c, (tm, pm), b, sag, depth + 1, out);
        } else { out.push(b.0); }
    }
    let mut out = vec![t0];
    for k in 0..4 {
        let (a, b) = (t0 + (t1 - t0) * k as f64 / 4.0, t0 + (t1 - t0) * (k + 1) as f64 / 4.0);
        rec(c, (a, c.ev(a).0), (b, c.ev(b).0), sag, 0, &mut out);
    }
    out
}

/// polyline parameterized by arc length: intersection curves, exact to their edge tolerance
pub struct PolyC { pub p: Vec<V>, pub s: Vec<f64> }
impl PolyC {
    pub fn new(pts: Vec<V>) -> Self {
        let mut p: Vec<V> = Vec::with_capacity(pts.len());
        for q in pts { if p.last().is_none_or(|l| norm(sub(q, *l)) > 0.0) { p.push(q); } }
        let mut s = vec![0.0];
        for w in p.windows(2) { s.push(s[s.len() - 1] + norm(sub(w[1], w[0]))); }
        PolyC { p, s }
    }
    fn seg(&self, t: f64) -> usize { self.s.partition_point(|&x| x <= t).clamp(1, self.p.len() - 1) - 1 }
}
impl Crv for PolyC {
    fn ev(&self, t: f64) -> (V, V, V) {
        let i = self.seg(t);
        let d = mulv(sub(self.p[i + 1], self.p[i]), 1.0 / (self.s[i + 1] - self.s[i]));
        (addv(self.p[i], mulv(d, t - self.s[i])), d, [0.0; 3])
    }
    fn range(&self) -> (f64, f64) { (0.0, self.s[self.s.len() - 1]) }
    fn param_of(&self, q: V) -> Option<f64> {
        (0..self.p.len() - 1).map(|i| {
            let ab = sub(self.p[i + 1], self.p[i]);
            let u = (dot(sub(q, self.p[i]), ab) / dot(ab, ab)).clamp(0.0, 1.0);
            (norm(sub(q, addv(self.p[i], mulv(ab, u)))), self.s[i] + u * (self.s[i + 1] - self.s[i]))
        }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1)
    }
    fn smooth(&self) -> bool { false }
    fn kind(&self) -> CrvKind<'_> { CrvKind::Polyline(self) }
    fn breaks(&self, t0: f64, t1: f64) -> Option<Vec<f64>> {
        let (lo, hi) = (t0.min(t1), t0.max(t1));
        let mut b: Vec<f64> = std::iter::once(lo).chain(self.s.iter().copied().filter(|&x| x > lo && x < hi)).chain(std::iter::once(hi)).collect();
        if t0 > t1 { b.reverse(); }
        Some(b)
    }
}
/// consecutive pieces as one curve: piece i, over [a, b] of its own parameter (a > b runs it backwards), takes
/// the parameters [i, i + 1]
pub struct CompC { pub parts: Vec<(Box<dyn Crv>, f64, f64)> }
impl CompC {
    /// the piece, its parameter and the parameter's rate at `t`
    fn at(&self, t: f64) -> (&dyn Crv, f64, f64) {
        let i = (t.floor().max(0.0) as usize).min(self.parts.len() - 1);
        let (c, a, b) = &self.parts[i];
        (c.as_ref(), a + (t - i as f64) * (b - a), b - a)
    }
}
impl Crv for CompC {
    fn ev(&self, t: f64) -> (V, V, V) { let (c, u, k) = self.at(t); let (p, d, dd) = c.ev(u); (p, mulv(d, k), mulv(dd, k * k)) }
    fn point(&self, t: f64) -> V { let (c, u, _) = self.at(t); c.point(u) }
    fn range(&self) -> (f64, f64) { (0.0, self.parts.len() as f64) }
    fn spans(&self) -> usize { self.parts.iter().map(|p| p.0.spans()).sum() }
    fn smooth(&self) -> bool { false }
    /// the joints, and a fixed subdivision of each piece that is not straight
    fn breaks(&self, t0: f64, t1: f64) -> Option<Vec<f64>> {
        let (lo, hi) = (t0.min(t1), t0.max(t1));
        let mut b = vec![lo];
        for (i, (c, _, _)) in self.parts.iter().enumerate() {
            let n = if matches!(c.kind(), CrvKind::Form(Form::Line { .. })) { 1 } else { 16 };
            b.extend((0..n).map(|k| i as f64 + k as f64 / n as f64).filter(|&x| x > lo && x < hi));
        }
        b.push(hi);
        if t0 > t1 { b.reverse(); }
        Some(b)
    }
    fn kind(&self) -> CrvKind<'_> { CrvKind::Opaque }
}

/// a curve run the other way: p(t) = c(-t), on the negated range
pub struct RevC(pub Box<dyn Crv>);
impl Crv for RevC {
    fn ev(&self, t: f64) -> (V, V, V) { let (p, d, dd) = self.0.ev(-t); (p, mulv(d, -1.0), dd) }
    fn point(&self, t: f64) -> V { self.0.point(-t) }
    fn range(&self) -> (f64, f64) { let (a, b) = self.0.range(); (-b, -a) }
    fn spans(&self) -> usize { self.0.spans() }
    fn periodic(&self) -> bool { self.0.periodic() }
    fn param_of(&self, p: V) -> Option<f64> { self.0.param_of(p).map(|t| -t) }
    fn breaks(&self, t0: f64, t1: f64) -> Option<Vec<f64>> { self.0.breaks(-t0, -t1).map(|v| v.into_iter().map(|x| -x).collect()) }
    fn kind(&self) -> CrvKind<'_> {
        match self.0.kind() {
            CrvKind::Form(Form::Line { o, d }) => CrvKind::Form(Form::Line { o, d: mulv(d, -1.0) }),
            CrvKind::Form(Form::Conic { c, x, y, a, b }) => CrvKind::Form(Form::Conic { c, x, y: mulv(y, -1.0), a, b }),
            _ => CrvKind::Opaque,
        }
    }
    fn smooth(&self) -> bool { self.0.smooth() }
}
pub struct LineC { pub o: V, pub d: V }
impl Crv for LineC {
    fn ev(&self, t: f64) -> (V, V, V) { (addv(self.o, mulv(self.d, t)), self.d, [0.0; 3]) }
    fn range(&self) -> (f64, f64) { (-1e300, 1e300) }
    fn param_of(&self, p: V) -> Option<f64> { Some(dot(sub(p, self.o), self.d) / dot(self.d, self.d)) }
    fn breaks(&self, t0: f64, t1: f64) -> Option<Vec<f64>> { Some(vec![t0, t1]) }
    fn form(&self) -> Option<Form> { Some(Form::Line { o: self.o, d: self.d }) }
    fn kind(&self) -> CrvKind<'_> { CrvKind::Form(Form::Line { o: self.o, d: self.d }) }
}
/// circle (a = b) or ellipse: c + a cos t x + b sin t y, with x, y unit vectors (conjugate directions, not
/// necessarily orthogonal)
pub struct ConicC { pub c: V, pub x: V, pub y: V, pub a: f64, pub b: f64 }
impl Crv for ConicC {
    fn ev(&self, t: f64) -> (V, V, V) { let (s, c) = t.dsin_cos(); (addv(self.c, addv(mulv(self.x, self.a * c), mulv(self.y, self.b * s))), addv(mulv(self.x, -self.a * s), mulv(self.y, self.b * c)), addv(mulv(self.x, -self.a * c), mulv(self.y, -self.b * s))) }
    fn range(&self) -> (f64, f64) { (0.0, 2.0 * PI) }
    fn periodic(&self) -> bool { true }
    fn point(&self, t: f64) -> V { let (s, c) = t.dsin_cos(); addv(self.c, addv(mulv(self.x, self.a * c), mulv(self.y, self.b * s))) }
    /// q - c = a cos t x + b sin t y solved in the plane of x and y (least squares through the Gram matrix)
    fn param_of(&self, p: V) -> Option<f64> {
        let q = sub(p, self.c);
        let (xy, r1, r2) = (dot(self.x, self.y), dot(q, self.x), dot(q, self.y));
        let det = 1.0 - xy * xy;
        let (al, be) = ((r1 - xy * r2) / det, (r2 - xy * r1) / det);
        Some((be / self.b).datan2(al / self.a).rem_euclid(2.0 * PI))
    }
    fn form(&self) -> Option<Form> { Some(Form::Conic { c: self.c, x: self.x, y: self.y, a: self.a, b: self.b }) }
    fn kind(&self) -> CrvKind<'_> { CrvKind::Form(Form::Conic { c: self.c, x: self.x, y: self.y, a: self.a, b: self.b }) }
}
pub struct BspC { pub p: usize, pub k: Vec<f64>, pub cp: Vec<[f64; 4]> }
impl Crv for BspC {
    /// C1 when the degree is at least 2 and no interior knot is repeated degree times or more
    fn smooth(&self) -> bool {
        if self.p < 2 { return false; }
        let inner = &self.k[self.p + 1..self.k.len() - self.p - 1];
        inner.chunk_by(|a, b| a == b).all(|run| run.len() < self.p)
    }
    fn ev(&self, t: f64) -> (V, V, V) {
        let (r0, r1) = self.range();
        let t = t.clamp(r0, r1);
        let n = self.cp.len() - 1;
        let s = span(n, self.p, t, &self.k);
        let b = ders(s, t, self.p, &self.k);
        let mut a = [[0.0; 4]; 3];
        for i in 0..=self.p { let c = self.cp[s - self.p + i]; for d in 0..3 { for k in 0..4 { a[d][k] += b[d][i] * c[k]; } } }
        let g = |x: [f64; 4]| [x[0], x[1], x[2]];
        let w = a[0][3];
        let p = mulv(g(a[0]), 1.0 / w);
        let d1 = mulv(sub(g(a[1]), mulv(p, a[1][3])), 1.0 / w);
        let d2 = mulv(sub(sub(g(a[2]), mulv(d1, 2.0 * a[1][3])), mulv(p, a[2][3])), 1.0 / w);
        (p, d1, d2)
    }
    fn point(&self, t: f64) -> V {
        let t = t.clamp(self.k[self.p], self.k[self.k.len() - 1 - self.p]);
        let s = span(self.cp.len() - 1, self.p, t, &self.k);
        let b = basis(s, t, self.p, &self.k);
        let mut a = [0.0; 4];
        for i in 0..=self.p { let c = self.cp[s - self.p + i]; for k in 0..4 { a[k] += b[i] * c[k]; } }
        mulv([a[0], a[1], a[2]], 1.0 / a[3])
    }
    fn range(&self) -> (f64, f64) { (self.k[self.p], self.k[self.k.len() - 1 - self.p]) }
    fn spans(&self) -> usize { self.cp.len() - self.p }
    fn kind(&self) -> CrvKind<'_> { CrvKind::Bspline(self) }
}
/// closest curve parameter on the curve's range (closed form where the curve provides one). Coarse-to-fine:
/// the distance is sampled 8 times per span (16..=200 samples), every sampled local minimum is refined by Newton
/// on the stationarity condition (r . c' = 0), and the refined candidate nearest to `p` wins (earliest on ties).
pub fn t_of(c: &dyn Crv, p: V) -> f64 {
    if let Some(t) = c.param_of(p) { return t; }
    let (a, b) = c.range();
    let n = (8 * c.spans()).clamp(16, 200);
    let d: Vec<f64> = (0..=n).map(|i| norm(sub(c.point(a + (b - a) * i as f64 / n as f64), p))).collect();
    let mut cand: Vec<usize> = (0..=n).filter(|&i| (i == 0 || d[i] < d[i - 1]) && (i == n || d[i] <= d[i + 1])).collect();
    cand.sort_by(|&i, &j| d[i].total_cmp(&d[j]).then(i.cmp(&j)));
    let refine = |i: usize| {
        let mut t = a + (b - a) * i as f64 / n as f64;
        // Newton on r . c' = 0; where the curvature term makes the slope non-positive the Gauss-Newton slope |c'|^2 takes
        // its place, and a step that does not shorten the distance is halved (a far start on a strongly curved spline)
        for _ in 0..50 {
            let (q, d1, d2) = c.ev(t);
            let r = sub(q, p);
            let (f, g) = (dot(r, d1), dot(d1, d1));
            let fp = g + dot(r, d2);
            let step = -f / if fp > 0.5 * g { fp } else { g };
            if !(g > 1e-300) { break; }
            let d0 = dot(r, r);
            let mut s = step;
            let mut nt = (t + s).clamp(a, b);
            for _ in 0..30 { let w = sub(c.point(nt), p); if dot(w, w) <= d0 * (1.0 + 1e-14) { break; } s *= 0.5; nt = (t + s).clamp(a, b); }
            if (nt - t).abs() < 1e-16 { break; }
            t = nt;
        }
        t
    };
    let mut best = (a, f64::MAX);
    for &i in cand.iter().take(4) { let t = refine(i); let e = norm(sub(c.point(t), p)); if e < best.1 { best = (t, e); } }
    best.0
}

/// surface of linear extrusion: c(u) + v d, u bounded by the face
pub struct ExtrS { pub c: Box<dyn Crv>, pub d: V, pub u0: f64, pub u1: f64, pub v0: f64, pub v1: f64 }
impl Surf for ExtrS {
    fn ev(&self, u: f64, v: f64) -> D2 { let (p, d1, d2) = self.c.ev(u); D2 { p: addv(p, mulv(self.d, v)), u: d1, v: self.d, uu: d2, uv: [0.0; 3], vv: [0.0; 3] } }
    fn dom(&self) -> [f64; 4] { [self.u0, self.u1, self.v0, self.v1] }
    fn per_u(&self) -> bool { self.c.periodic() }
    fn uv_of(&self, p: V) -> [f64; 2] { uv_newton(self, p) }
    fn kind(&self) -> SurfKind<'_> { SurfKind::Extrusion { c: self.c.as_ref(), d: self.d } }
}
/// surface of revolution of profile c about the axis (a, z), v = angle
/// surface of revolution of the profile curve `c` about the axis (`a`, `z`); u is the angle about the axis (periodic),
/// v the profile parameter: the same parametrization as the sphere and the cone, whose poles are the ends of v
pub struct RevS { pub c: Box<dyn Crv>, pub a: V, pub z: V }
impl Surf for RevS {
    fn ev(&self, u: f64, v: f64) -> D2 {
        let (p, d1, d2) = self.c.ev(v);
        let (s, c) = u.dsin_cos();
        let z = self.z;
        let rot = |q: V| addv(addv(mulv(q, c), mulv(cross(z, q), s)), mulv(z, dot(z, q) * (1.0 - c)));
        let drot = |q: V| addv(mulv(q, -s), addv(mulv(cross(z, q), c), mulv(z, dot(z, q) * s)));
        let ddrot = |q: V| addv(mulv(q, -c), addv(mulv(cross(z, q), -s), mulv(z, dot(z, q) * c)));
        let q = sub(p, self.a);
        D2 { p: addv(self.a, rot(q)), u: drot(q), v: rot(d1), uu: ddrot(q), uv: drot(d1), vv: rot(d2) }
    }
    fn dom(&self) -> [f64; 4] { let (a, b) = self.c.range(); [0.0, 2.0 * PI, a, b] }
    fn per_u(&self) -> bool { true }
    fn periods(&self) -> [f64; 2] { [2.0 * PI, 0.0] }
    /// an end of the profile on the axis is a pole (the profile's ends are at distance 0 from the axis there)
    fn poles(&self) -> [bool; 2] {
        let (t0, t1) = self.c.range();
        let (p0, p1) = (self.c.ev(t0).0, self.c.ev(t1).0);
        let tol = 1e-7 * norm(sub(p1, p0));
        let on_axis = |p: V| norm(cross(sub(p, self.a), unit(self.z))) <= tol;
        [on_axis(p0), on_axis(p1)]
    }
    fn uv_of(&self, p: V) -> [f64; 2] { uv_newton(self, p) }
    fn kind(&self) -> SurfKind<'_> { SurfKind::Revolution { c: self.c.as_ref(), a: self.a, z: unit(self.z) } }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// a finite line segment as a profile
    struct Seg { o: V, d: V }
    impl Crv for Seg {
        fn ev(&self, t: f64) -> (V, V, V) { (addv(self.o, mulv(self.d, t)), self.d, [0.0; 3]) }
        fn range(&self) -> (f64, f64) { (0.0, 1.0) }
        fn param_of(&self, p: V) -> Option<f64> { Some(dot(sub(p, self.o), self.d) / dot(self.d, self.d)) }
        fn breaks(&self, t0: f64, t1: f64) -> Option<Vec<f64>> { Some(vec![t0, t1]) }
        fn form(&self) -> Option<Form> { None }
        fn kind(&self) -> CrvKind<'_> { CrvKind::Opaque }
    }
    /// a profile ending on the axis gives a pole there (u is the angle, v the profile parameter: the sphere's and
    /// cone's convention); one ending off the axis gives none
    #[test]
    fn revolution_poles_are_the_profile_ends_on_the_axis() {
        let z = [0.0, 0.0, 1.0];
        let cone = RevS { c: Box::new(Seg { o: [0.0, 0.0, 0.0], d: [1.0, 0.0, 2.0] }), a: [0.0; 3], z };
        assert_eq!(cone.poles(), [true, false]);
        assert!(cone.per_u() && !cone.per_v());
        let d = cone.ev(std::f64::consts::FRAC_PI_2, 0.5);
        assert!(norm(sub(d.p, [0.0, 0.5, 1.0])) < 1e-12, "{:?}", d.p);
        let band = RevS { c: Box::new(Seg { o: [1.0, 0.0, 0.0], d: [0.0, 0.0, 1.0] }), a: [0.0; 3], z };
        assert_eq!(band.poles(), [false, false]);
    }
}
