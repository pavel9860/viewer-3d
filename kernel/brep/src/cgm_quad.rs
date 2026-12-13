//! The IR surface of a body surface and the inverse of its parametrization, which the p-curve fits use.
//!
//! Plane, cylinder, cone, sphere and torus map to IR kinds 1, 2, 6, 3, 4 with a closed-form inverse; B-spline and Bezier
//! surfaces to kind 5, extrusions to 12, revolutions to 9 (profile curves as lines or B-splines, a conic as its
//! rational spline); a surface without closed form is fitted by a B-spline (kind 5) and the deviation is a loss.
//! Those not given by formula are inverted by Newton steps from the previous point of a curve.
use kcore::dmath::Det;
use crate::cgm::Model;
use crate::convert::{conic_arc, euclid, polyline_spline};
use crate::fit::{fit_curve, fit_surface, Losses};
use crate::geom::*;
use crate::nurbs::{BspC, BspS, Crv, CrvKind, Form};
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

/// an IR surface (kind and parameters), the surface object a reader makes of it, and its parameter periods
pub struct Quad { pub kind: u32, pub p: Vec<f64>, inv: Inv, pub s: Arc<dyn Surf>, pub per: [f64; 2] }
enum Inv {
    Plane { o: V, a: V, b: V },
    Cyl { o: V, x: V, y: V, z: V, su: f64 },
    Cone { o: V, x: V, y: V, z: V, su: f64, sa: f64, ca: f64 },
    Sphere { o: V, x: V, y: V, z: V, k: f64 },
    Torus { o: V, x: V, y: V, z: V, big: f64, r: f64, su: f64, sv: f64 },
    Generic,
}

/// `v` moved by whole periods to the branch nearest `at`
pub fn near(v: f64, at: f64, per: f64) -> f64 { v + ((at - v) / per).round() * per }

/// a vector perpendicular to `z`
fn perp(z: V) -> V {
    let a = if z[0].abs() < 0.9 * norm(z) { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    unit(sub(a, mulv(z, dot(a, z) / dot(z, z))))
}

impl Quad {
    fn new(kind: u32, p: Vec<f64>, inv: Inv) -> Result<Quad, String> {
        let s = Model::default().surface_from(kind, &p)?;
        let per = match &inv {
            Inv::Plane { .. } => [0.0, 0.0],
            Inv::Cyl { su, .. } | Inv::Cone { su, .. } => [TAU * su, 0.0],
            Inv::Sphere { k, .. } => [TAU * k, 0.0],
            Inv::Torus { su, sv, .. } => [TAU * su, TAU * sv],
            Inv::Generic => {
                // a closed surface that is not periodic (a spline cylinder) chains across its seam like a periodic one
                let (d, per) = (s.dom(), s.periods());
                let span = |a: usize| {
                    let (lo, hi) = (d[2 * a], d[2 * a + 1]);
                    if per[a] > 0.0 || hi - lo > 1e6 { return per[a]; }
                    let at = |x: f64, y: f64| if a == 0 { s.point(x, y) } else { s.point(y, x) };
                    let o = 1 - a;
                    // across the other parameter (its middle, where it is unbounded) the seam closes alike
                    let ts: Vec<f64> = if d[2 * o + 1] - d[2 * o] > 1e6 { vec![0.0] } else { (0..=4).map(|k| d[2 * o] + (d[2 * o + 1] - d[2 * o]) * k as f64 / 4.0).collect() };
                    let size = ts.iter().flat_map(|&t| (1..=8).map(move |k| (t, k))).map(|(t, k)| norm(sub(at(lo + (hi - lo) * k as f64 / 8.0, t), at(lo, t)))).fold(1e-300f64, f64::max);
                    let gap = |w: f64| ts.iter().map(|&t| norm(sub(at(lo, t), at(lo + w, t)))).fold(0.0, f64::max);
                    // the smallest closing period: a profile written as three turns closes after one
                    let w = hi - lo;
                    if gap(w) > 1e-9 * size { 0.0 } else if gap(w / 3.0) <= 1e-9 * size { w / 3.0 } else { w }
                };
                [span(0), span(1)]
            }
        };
        Ok(Quad { kind, p, inv, s, per })
    }
    /// the axes of a plane, when it is one
    pub fn plane(&self) -> Option<(V, V)> { if let Inv::Plane { a, b, .. } = self.inv { Some((a, b)) } else { None } }
    /// (u, v) of a point of the surface; None where the coordinate is free (a pole, an apex, the torus axis)
    fn inverse(&self, p: V) -> [Option<f64>; 2] {
        let ang = |w: V, x: V, y: V| { let (a, b) = (dot(w, x), dot(w, y)); (b.datan2(a), a.dhypot(b)) };
        let (u, v) = match &self.inv {
            Inv::Plane { o, a, b } => {
                let (w, aa, ab, bb) = (sub(p, *o), dot(*a, *a), dot(*a, *b), dot(*b, *b));
                let (r1, r2, det) = (dot(w, *a), dot(w, *b), aa * bb - ab * ab);
                (Some((bb * r1 - ab * r2) / det), (aa * r2 - ab * r1) / det)
            }
            Inv::Cyl { o, x, y, z, su } => { let w = sub(p, *o); (Some(su * ang(w, *x, *y).0), dot(w, *z)) }
            Inv::Cone { o, x, y, z, su, sa, ca } => {
                let w = sub(p, *o);
                let v = dot(w, *z) / sa;
                let (a, rho) = ang(w, *x, *y);
                let a = if v * ca < 0.0 { a + PI } else { a };
                ((rho > 1e-7 * (1.0 + v.abs())).then_some(su * a), v)
            }
            Inv::Sphere { o, x, y, z, k } => {
                let w = sub(p, *o);
                let (a, rho) = ang(w, *x, *y);
                ((rho > 1e-7 * norm(w)).then_some(k * a), k * dot(w, *z).datan2(rho))
            }
            Inv::Torus { o, x, y, z, big, r, su, sv } => {
                let w = sub(p, *o);
                let (a, rho) = ang(w, *x, *y);
                ((rho > 1e-7 * (big + r)).then_some(su * a), sv * dot(w, *z).datan2(rho - big))
            }
            Inv::Generic => { let w = self.middle(self.global(p)); let f = self.free(w); return [(!f[0]).then_some(w[0]), (!f[1]).then_some(w[1])]; }
        };
        [u, Some(v)]
    }
    /// parameters of a point with no guess: a grid over the domain (one period, or a box about the point where the
    /// domain is unbounded), then Newton steps
    fn global(&self, p: V) -> [f64; 2] {
        let d = self.s.dom();
        let lim = |a: usize| {
            let (lo, hi) = (d[2 * a], d[2 * a + 1]);
            if hi - lo < 1e6 { (lo, hi) } else if self.per[a] > 0.0 { (0.0, self.per[a]) } else { (-1e300, 1e300) }
        };
        let (mut u, mut v) = (lim(0), lim(1));
        // an unbounded parameter ranges over what the surface's size about the point allows: how far the point is from the
        // surface at the other parameter's samples, in steps of the surface's speed along it
        for a in 0..2 {
            let r = if [u, v][a].1 > 1e299 {
                let o = [u, v][1 - a];
                let o = if o.1 > 1e299 { (0.0, 0.0) } else { o };
                let (mut far, mut speed) = (0.0f64, f64::MAX);
                for k in 0..=16 {
                    let t = o.0 + (o.1 - o.0) * k as f64 / 16.0;
                    let w = if a == 0 { [0.0, t] } else { [t, 0.0] };
                    let e = self.s.ev1(w[0], w[1]);
                    far = far.max(norm(sub(e.p, p)));
                    speed = speed.min(norm(if a == 0 { e.u } else { e.v }));
                }
                if speed > 0.0 && speed.is_finite() { 1.5 * far / speed + 1.0 } else { 2.0 * norm(p) + 1.0 }
            } else { 0.0 };
            if r > 0.0 { if a == 0 { u = (-r, r) } else { v = (-r, r) } }
        }
        if self.kind == 9 || self.kind == 12 { return self.swept(p, u); }
        let mut grid: Vec<([f64; 2], f64, usize)> = vec![];
        for i in 0..=32 { for j in 0..=32 {
            let w = [u.0 + (u.1 - u.0) * i as f64 / 32.0, v.0 + (v.1 - v.0) * j as f64 / 32.0];
            grid.push((w, norm(sub(self.s.point(w[0], w[1]), p)), j));
        } }
        // the grid is coarse over a wide domain, and the error along one parameter hides the other's: the nearest few
        // cells are each narrowed down on finer grids and refined, the closest result is kept
        grid.sort_by(|a, b| a.1.total_cmp(&b.1));
        let (hu, hv) = ((u.1 - u.0) / 32.0, (v.1 - v.0) / 32.0);
        let dist = |w: [f64; 2]| norm(sub(self.s.point(w[0], w[1]), p));
        // (cells next to an apex tie across the whole circle about it: one cell per column of the second parameter)
        let mut seen = [false; 33];
        let cand: Vec<_> = grid.iter().filter(|g| !std::mem::replace(&mut seen[g.2], true)).take(4).collect();
        cand.into_iter().map(|g| {
            let (mut c, mut h) = (g.0, [hu, hv]);
            for _ in 0..6 {
                let mut best = (c, f64::MAX);
                for i in -4..=4 { for j in -4..=4 {
                    let w = [(c[0] + h[0] * i as f64 / 4.0).clamp(u.0, u.1), (c[1] + h[1] * j as f64 / 4.0).clamp(v.0, v.1)];
                    let e = dist(w);
                    if e < best.1 { best = (w, e); }
                } }
                c = best.0;
                h = [h[0] / 2.0, h[1] / 2.0];
            }
            // Newton may leave the basin: its result counts only where it is nearer
            let w = uv_refine(self.s.as_ref(), p, c);
            if dist(w) <= dist(c) { (w, dist(w)) } else { (c, dist(c)) }
        }).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0).unwrap()
    }
    /// A surface swept from its profile (revolution, extrusion): the other parameter that is nearest follows from the
    /// profile's, so only the profile parameter is searched: its samples, then Newton from each local minimum
    fn swept(&self, p: V, u: (f64, f64)) -> [f64; 2] {
        let f = |t: f64| -> ([f64; 2], f64) {
            let c = self.s.point(t, 0.0);
            if self.kind == 12 {
                let d = [self.p[0], self.p[1], self.p[2]];
                let v = dot(sub(p, c), d) / dot(d, d);
                ([t, v], norm(sub(sub(p, c), mulv(d, v))))
            } else {
                let at = |k: usize| [self.p[k], self.p[k + 1], self.p[k + 2]];
                let (o, x, y, z) = (at(0), at(3), at(6), at(9));
                let (w, q) = (sub(c, o), sub(p, o));
                let (a0, a1) = ((dot(w, y)).datan2(dot(w, x)), (dot(q, y)).datan2(dot(q, x)));
                let (r0, r1) = ((dot(w, x)).dhypot(dot(w, y)), (dot(q, x)).dhypot(dot(q, y)));
                ([t, a1 - a0], (r0 - r1).dhypot(dot(w, z) - dot(q, z)))
            }
        };
        const N: usize = 128;
        let g: Vec<([f64; 2], f64)> = (0..=N).map(|i| f(u.0 + (u.1 - u.0) * i as f64 / N as f64)).collect();
        let mut mins: Vec<usize> = (0..=N).filter(|&i| (i == 0 || g[i].1 <= g[i - 1].1) && (i == N || g[i].1 <= g[i + 1].1)).collect();
        mins.sort_by(|&a, &b| g[a].1.total_cmp(&g[b].1));
        let dist = |w: [f64; 2]| norm(sub(self.s.point(w[0], w[1]), p));
        mins.iter().take(4).map(|&i| {
            let w = uv_refine(self.s.as_ref(), p, g[i].0);
            if dist(w) <= dist(g[i].0) { (w, dist(w)) } else { (g[i].0, dist(g[i].0)) }
        }).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0).unwrap()
    }
    /// the copy of `w` in the middle of a domain that spans several periods
    fn middle(&self, mut w: [f64; 2]) -> [f64; 2] {
        let d = self.s.dom();
        for a in 0..2 {
            let (lo, hi) = (d[2 * a], d[2 * a + 1]);
            if self.per[a] > 0.0 && hi - lo < 1e6 && hi - lo > 1.5 * self.per[a] { w[a] = near(w[a], 0.5 * (lo + hi), self.per[a]); }
        }
        w
    }
    /// Newton cannot move from a point where the surface is singular (the Jacobian has no inverse); a step along the
    /// parameter that still has a derivative, which is the way out of an apex or a pole along an edge
    fn leave_pole(&self, p: V, mut w: [f64; 2]) -> [f64; 2] {
        for _ in 0..8 {
            let e = self.s.ev1(w[0], w[1]);
            let (a, b) = (norm(e.u), norm(e.v));
            if a.min(b) > 1e-9 * a.max(b) { return w; }
            let (t, k) = if a > b { (e.u, 0) } else { (e.v, 1) };
            let step = dot(sub(p, e.p), t) / dot(t, t);
            if step.abs() <= 1e-15 * (1.0 + w[k].abs()) { return w; }
            let d = self.s.dom();
            w[k] = (w[k] + step).clamp(d[2 * k], d[2 * k + 1]);
        }
        w
    }
    /// which parameters are free at `w`: the surface's derivative along them vanishes
    fn free(&self, w: [f64; 2]) -> [bool; 2] {
        let e = self.s.ev1(w[0], w[1]);
        let (a, b) = (norm(e.u), norm(e.v));
        let m = a.max(b);
        [a <= 1e-9 * m, b <= 1e-9 * m]
    }
    /// whether the surface is singular at `w` (a pole, an apex, an edge collapsed to a point)
    pub fn singular(&self, w: [f64; 2]) -> bool {
        let e = self.s.ev1(w[0], w[1]);
        let (a, b) = (norm(e.u), norm(e.v));
        a.min(b) <= 1e-9 * a.max(b) || norm(cross(e.u, e.v)) <= 1e-9 * a * b
    }
    /// continuous parameters of `p` on the branch nearest `at`; a free parameter keeps `at`'s
    pub fn uv_near(&self, p: V, at: [f64; 2]) -> [f64; 2] {
        let w = match self.inv {
            Inv::Generic => {
                // closest point from the previous point's parameters (an edge off its surface still has one)
                let w = uv_refine(self.s.as_ref(), p, self.leave_pole(p, at));
                let f = self.free(w);
                [if f[0] { at[0] } else { w[0] }, if f[1] { at[1] } else { w[1] }]
            }
            _ => { let i = self.inverse(p); [i[0].unwrap_or(at[0]), i[1].unwrap_or(at[1])] }
        };
        [0, 1].map(|a| if self.per[a] > 0.0 { near(w[a], at[a], self.per[a]) } else { w[a] })
    }
    /// parameters of a point with nothing to continue from
    pub fn uv_first(&self, p: V) -> [f64; 2] { let i = self.inverse(p); [i[0].unwrap_or(0.0), i[1].unwrap_or(0.0)] }
    /// continuous parameters along a run of points, walked from the sample whose closest point is the best determined (near an
    /// apex the closest point of a sample is ambiguous between the branches: the samples farther off decide)
    pub fn track(&self, pts: &[V]) -> Vec<[f64; 2]> {
        let n = pts.len();
        let scale = pts.iter().fold(0.0f64, |m, p| m.max(norm(*p))) + 1.0;
        let first = |a: usize| pts.iter().find_map(|&p| self.inverse(p)[a]).unwrap_or(0.0);
        let mut best: Option<(f64, usize, [f64; 2])> = None;
        for k in [n / 2, n / 4, 3 * n / 4, 0, n - 1] {
            let i = self.inverse(pts[k]);
            let w = [i[0].unwrap_or_else(|| first(0)), i[1].unwrap_or_else(|| first(1))];
            let d = norm(sub(self.s.point(w[0], w[1]), pts[k]));
            if best.map_or(true, |b| d < b.0) { best = Some((d, k, w)); }
            if d <= 1e-4 * scale { break; }
        }
        let (_, k0, w0) = best.unwrap();
        let mut out = vec![w0; n];
        let mut at = w0;
        for k in k0 + 1..n { at = self.uv_near(pts[k], at); out[k] = at; }
        at = w0;
        for k in (0..k0).rev() { at = self.uv_near(pts[k], at); out[k] = at; }
        out
    }
}

fn cat(parts: &[&[f64]]) -> Vec<f64> { parts.concat() }

/// `[3, degree, nk, knots, np, rational, poles, weights]`, the placement applied to the poles
fn spline_data(k: &BspC, rg: &Rigid) -> Vec<f64> {
    let rat = k.cp.iter().any(|q| q[3] != 1.0);
    let mut d = vec![3.0, k.p as f64, k.k.len() as f64];
    d.extend(&k.k);
    d.extend([k.cp.len() as f64, rat as u8 as f64]);
    for q in &k.cp { d.extend(rg.pt(euclid(q))); }
    if rat { d.extend(k.cp.iter().map(|q| q[3])); }
    d
}

/// a profile curve of a revolution or extrusion: a line `[2, o, d]` or a B-spline
fn profile(c: &dyn Crv, rg: &Rigid, tol: f64, losses: &mut Losses) -> Vec<f64> {
    let (t0, t1) = c.range();
    match c.kind() {
        CrvKind::Form(Form::Line { o, d }) => cat(&[&[2.0], &rg.pt(o), &rg.dir(d)]),
        CrvKind::Form(Form::Conic { c, x, y, a, b }) => {
            // a whole turn is written as three: the IR profile has no period, a face across the seam needs room both ways
            let w = if t1 - t0 >= TAU - 1e-9 { TAU } else { 0.0 };
            spline_data(&conic_arc(rg.pt(c), mulv(rg.dir(x), a), mulv(rg.dir(y), b), t0 - w, t1 + w), &Rigid::ID)
        }
        // a straight piece is the whole line: a face may reach past the piece the file's curve covers
        CrvKind::Bspline(k) if k.p == 1 && k.cp.len() == 2 && k.cp.iter().all(|q| q[3] == 1.0) => {
            let (a, b) = (k.cp[0], k.cp[1]);
            let (t0, t1) = (k.k[1], k.k[k.k.len() - 2]);
            let d = mulv(sub([b[0], b[1], b[2]], [a[0], a[1], a[2]]), 1.0 / (t1 - t0));
            cat(&[&[2.0], &rg.pt(sub([a[0], a[1], a[2]], mulv(d, t0))), &rg.dir(d)])
        }
        CrvKind::Bspline(k) => three_turns(k).map_or_else(|| spline_data(k, rg), |t| spline_data(&t, rg)),
        CrvKind::Polyline(p) => spline_data(&polyline_spline(p), rg),
        CrvKind::Placed { c, r, t } => profile(c, &rg.after(&Rigid { r: *r, t }), tol, losses),
        CrvKind::Opaque => {
            let f = fit_curve(c, t0.min(t1), t0.max(t1), tol);
            losses.add("curve without closed form fitted by a spline", f.dev);
            spline_data(&f.s, rg)
        }
    }
}

/// a clamped closed spline repeated over three periods (the same curve, parameters shifted), so that a face across the
/// seam finds its parameters in the IR profile, which has no period
fn three_turns(k: &BspC) -> Option<BspC> {
    let (p, n, m) = (k.p, k.cp.len(), k.k.len());
    let (a, b) = (k.k[0], k.k[m - 1]);
    let eu = euclid;
    let size = k.cp.iter().map(|q| norm(sub(eu(q), eu(&k.cp[0])))).fold(0.0, f64::max);
    let clamped = k.k[p] == a && k.k[m - 1 - p] == b;
    if p == 0 || !clamped || norm(sub(eu(&k.cp[0]), eu(&k.cp[n - 1]))) > 1e-9 * size || (k.cp[0][3] - k.cp[n - 1][3]).abs() > 1e-9 * k.cp[0][3] { return None; }
    let (t, inner) = (b - a, &k.k[p + 1..m - 1 - p]);
    let mut kn = vec![a; p + 1];
    kn.extend(inner);
    let mut cp = k.cp.clone();
    for c in 1..3 {
        kn.extend(vec![a + c as f64 * t; p]);
        kn.extend(inner.iter().map(|x| x + c as f64 * t));
        cp.extend(&k.cp[1..]);
    }
    kn.extend(vec![a + 3.0 * t; p + 1]);
    Some(BspC { p, k: kn, cp })
}

/// kind 5 parameters of a B-spline surface
fn spline_surface(k: &BspS, rg: &Rigid) -> Vec<f64> {
    let (nu, nv) = (k.cp.len(), k.cp[0].len());
    let rat = k.cp.iter().flatten().any(|q| q[3] != 1.0);
    let mut d = vec![k.pu as f64, k.pv as f64, nu as f64, nv as f64, rat as u8 as f64];
    d.extend(&k.ku);
    d.extend(&k.kv);
    for q in k.cp.iter().flatten() { d.extend(rg.pt(euclid(q))); }
    if rat { d.extend(k.cp.iter().flatten().map(|q| q[3])); }
    d
}

/// the IR surface of `s` after the placement `rg`; `win` is the window to fit where `s` has no closed form
pub fn quad(s: &dyn Surf, rg: &Rigid, win: Option<[f64; 4]>, tol: f64, losses: &mut Losses) -> Result<Quad, String> {
    let frame = |o: V, x: V, y: V, z: V| (rg.pt(o), rg.dir(x), rg.dir(y), rg.dir(z));
    let spline = |k: &BspS| Quad::new(5, spline_surface(k, rg), Inv::Generic);
    match s.kind() {
        SurfKind::Plane { o, a, b } => { let (o, a, b) = (rg.pt(o), rg.dir(a), rg.dir(b)); Quad::new(1, cat(&[&o, &a, &b]), Inv::Plane { o, a, b }) }
        SurfKind::Cylinder { o, x, y, z, r } => {
            let (o, x, y, _) = frame(o, x, y, z);
            Quad::new(2, cat(&[&o, &x, &y, &[r, r]]), Inv::Cyl { o, x, y, z: unit(cross(x, y)), su: r })
        }
        SurfKind::Cone { apex, x, y, z, t } => {
            // the IR cone grows with its axis: a cone whose radius falls along z has its axis reversed
            let (o, x, y, z) = frame(apex, x, y, z);
            let z = if t < 0.0 { mulv(z, -1.0) } else { z };
            let a = 1.0f64.datan2(t.abs());
            Quad::new(6, cat(&[&o, &x, &y, &z, &[a, 0.0, 1.0]]), Inv::Cone { o, x, y, z, su: 1.0, sa: a.dsin(), ca: a.dcos() })
        }
        SurfKind::Sphere { c, x, y, z, r } => {
            let (o, x, y, z) = frame(c, x, y, z);
            Quad::new(3, cat(&[&o, &mulv(x, r), &mulv(y, r), &mulv(z, r), &[r]]), Inv::Sphere { o, x, y, z, k: r })
        }
        SurfKind::Torus { c, x, y, z, big, r } => {
            let (o, x, y, z) = frame(c, x, y, z);
            Quad::new(4, cat(&[&o, &x, &y, &z, &[big, r]]), Inv::Torus { o, x, y, z, big, r, su: big, sv: r })
        }
        // 16 values only where the scales differ
        SurfKind::TorusScaled { c, x, y, z, big, r, su, sv } => {
            let (o, x, y, z) = frame(c, x, y, z);
            Quad::new(4, cat(&[&o, &x, &y, &z, &[big, r, su, sv]]), Inv::Torus { o, x, y, z, big, r, su, sv })
        }
        SurfKind::Bezier(z) => {
            let cp = (0..4).map(|i| (0..4).map(|j| { let q = z.cp[i * 4 + j]; [q[0], q[1], q[2], 1.0] }).collect()).collect();
            spline(&BspS { pu: 3, pv: 3, ku: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], kv: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], cp })
        }
        SurfKind::Bspline(k) => spline(k),
        SurfKind::Extrusion { c, d } => Quad::new(12, cat(&[&rg.dir(d), &profile(c, rg, tol, losses)]), Inv::Generic),
        SurfKind::Revolution { c, a, z } => {
            let (z, o) = (unit(rg.dir(z)), rg.pt(a));
            let x = perp(z);
            Quad::new(9, cat(&[&o, &x, &cross(z, x), &z, &[1.0], &profile(c, rg, tol, losses)]), Inv::Generic)
        }
        SurfKind::Placed { s, r, t } => quad(s, &rg.after(&Rigid { r: *r, t }), win, tol, losses),
        SurfKind::Opaque => {
            let w = win.ok_or("a surface without closed form has no finite window to fit")?;
            let f = fit_surface(s, w, tol);
            losses.add("surface without closed form fitted by a spline", f.dev);
            spline(&f.s)
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::RevS;

    /// a cone made as a revolution of a straight two-pole profile: the IR profile is the whole line, so a point beyond
    /// the piece, on either side of the apex, has parameters; and a run of points leaving the apex along the far side
    /// follows the surface (the first point is the apex, whose angle is free)
    #[test]
    fn a_revolved_line_is_the_whole_cone_and_a_walk_from_its_apex_stays_on_it() {
        let line = BspC { p: 1, k: vec![0.0, 0.0, 1.0, 1.0], cp: vec![[0.0, 0.0, 0.0, 1.0], [0.5, 0.0, 1.0, 1.0]] };
        let s = RevS { c: Box::new(line), a: [0.0; 3], z: [0.0, 0.0, 1.0] };
        let q = quad(&s, &Rigid::ID, None, 1e-6, &mut Losses::default()).unwrap();
        for p in [[0.75, 0.0, 1.5], [-0.25, 0.0, -0.5], [0.0, 0.3, 0.6]] {
            let w = q.uv_first(p);
            assert!(norm(sub(q.s.point(w[0], w[1]), p)) < 1e-9, "{p:?} -> {w:?}");
        }
        // along the generator at angle pi, from the apex outward
        let pts: Vec<V> = (0..=8).map(|k| { let t = 0.1 * k as f64; [-0.5 * t, 0.0, t] }).collect();
        for (p, w) in pts.iter().zip(q.track(&pts)) { assert!(norm(sub(q.s.point(w[0], w[1]), *p)) < 1e-9, "{p:?} -> {w:?}"); }
    }
}
