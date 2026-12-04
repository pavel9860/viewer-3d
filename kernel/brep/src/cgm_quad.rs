//! The IR surface of a body surface and the inverse of its parametrization, which the p-curve fits use.
//!
//! Plane, cylinder, cone, sphere and torus map to IR kinds 1, 2, 6, 3, 4 with a closed-form inverse; B-spline and Bezier
//! surfaces to kind 5, extrusions to 12, revolutions to 9 (profile curves as lines or B-splines, a conic as its
//! rational spline); a surface without closed form is fitted by a B-spline (kind 5) and the deviation is a loss.
//! Those not given by formula are inverted by Newton steps from the previous point of a curve.
use crate::cgm::Model;
use crate::convert::{conic_arc, polyline_spline};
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
    Torus { o: V, x: V, y: V, z: V, big: f64, r: f64 },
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
            Inv::Torus { big, r, .. } => [TAU * big, TAU * r],
            Inv::Generic => {
                // a closed surface that is not periodic (a spline cylinder) chains across its seam like a periodic one
                let (d, per) = (s.dom(), s.periods());
                let span = |a: usize| {
                    let (lo, hi) = (d[2 * a], d[2 * a + 1]);
                    if per[a] > 0.0 || hi - lo > 1e6 { return per[a]; }
                    let at = |x: f64, y: f64| if a == 0 { s.point(x, y) } else { s.point(y, x) };
                    let o = 1 - a;
                    let size = (0..=4).map(|k| norm(sub(at(lo, d[2 * o] + (d[2 * o + 1] - d[2 * o]) * k as f64 / 4.0), at(hi, d[2 * o])))).fold(1e-300f64, f64::max);
                    let gap = (0..=4).map(|k| { let t = d[2 * o] + (d[2 * o + 1] - d[2 * o]) * k as f64 / 4.0; norm(sub(at(lo, t), at(hi, t))) }).fold(0.0, f64::max);
                    if gap <= 1e-9 * size { hi - lo } else { 0.0 }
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
        let ang = |w: V, x: V, y: V| { let (a, b) = (dot(w, x), dot(w, y)); (b.atan2(a), a.hypot(b)) };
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
                ((rho > 1e-7 * norm(w)).then_some(k * a), k * dot(w, *z).atan2(rho))
            }
            Inv::Torus { o, x, y, z, big, r } => {
                let w = sub(p, *o);
                let (a, rho) = ang(w, *x, *y);
                ((rho > 1e-7 * (big + r)).then_some(big * a), r * dot(w, *z).atan2(rho - big))
            }
            Inv::Generic => { let w = self.global(p); let f = self.free(w); return [(!f[0]).then_some(w[0]), (!f[1]).then_some(w[1])]; }
        };
        [u, Some(v)]
    }
    /// parameters of a point with no guess: a grid over the domain (one period, or a box about the point where the
    /// domain is unbounded), then Newton steps
    fn global(&self, p: V) -> [f64; 2] {
        let d = self.s.dom();
        let lim = |a: usize| {
            let (lo, hi) = (d[2 * a], d[2 * a + 1]);
            if hi - lo < 1e6 { (lo, hi) } else if self.per[a] > 0.0 { (0.0, self.per[a]) } else { let r = 2.0 * norm(p) + 1.0; (-r, r) }
        };
        let (u, v) = (lim(0), lim(1));
        let mut best = ([u.0, v.0], f64::MAX);
        for i in 0..=32 { for j in 0..=32 {
            let w = [u.0 + (u.1 - u.0) * i as f64 / 32.0, v.0 + (v.1 - v.0) * j as f64 / 32.0];
            let e = norm(sub(self.s.point(w[0], w[1]), p));
            if e < best.1 { best = (w, e); }
        } }
        uv_refine(self.s.as_ref(), p, best.0)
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
                let w = uv_refine(self.s.as_ref(), p, at);
                let f = self.free(w);
                [if f[0] { at[0] } else { w[0] }, if f[1] { at[1] } else { w[1] }]
            }
            _ => { let i = self.inverse(p); [i[0].unwrap_or(at[0]), i[1].unwrap_or(at[1])] }
        };
        [0, 1].map(|a| if self.per[a] > 0.0 { near(w[a], at[a], self.per[a]) } else { w[a] })
    }
    /// parameters of a point with nothing to continue from
    pub fn uv_first(&self, p: V) -> [f64; 2] { let i = self.inverse(p); [i[0].unwrap_or(0.0), i[1].unwrap_or(0.0)] }
    /// continuous parameters along a run of points
    pub fn track(&self, pts: &[V]) -> Vec<[f64; 2]> {
        let mut at = [0, 1].map(|a| pts.iter().find_map(|&p| self.inverse(p)[a]).unwrap_or(0.0));
        pts.iter().map(|&p| { at = self.uv_near(p, at); at }).collect()
    }
}

fn cat(parts: &[&[f64]]) -> Vec<f64> { parts.concat() }

/// `[3, degree, nk, knots, np, rational, poles, weights]`, the placement applied to the poles
fn spline_data(k: &BspC, rg: &Rigid) -> Vec<f64> {
    let rat = k.cp.iter().any(|q| q[3] != 1.0);
    let mut d = vec![3.0, k.p as f64, k.k.len() as f64];
    d.extend(&k.k);
    d.extend([k.cp.len() as f64, rat as u8 as f64]);
    for q in &k.cp { d.extend(rg.pt([q[0] / q[3], q[1] / q[3], q[2] / q[3]])); }
    if rat { d.extend(k.cp.iter().map(|q| q[3])); }
    d
}

/// a profile curve of a revolution or extrusion: a line `[2, o, d]` or a B-spline
fn profile(c: &dyn Crv, rg: &Rigid, tol: f64, losses: &mut Losses) -> Vec<f64> {
    let (t0, t1) = c.range();
    match c.kind() {
        CrvKind::Form(Form::Line { o, d }) => cat(&[&[2.0], &rg.pt(o), &rg.dir(d)]),
        CrvKind::Form(Form::Conic { c, x, y, a, b }) => spline_data(&conic_arc(rg.pt(c), mulv(rg.dir(x), a), mulv(rg.dir(y), b), t0, t1), &Rigid::ID),
        CrvKind::Bspline(k) => spline_data(k, rg),
        CrvKind::Polyline(p) => spline_data(&polyline_spline(p), rg),
        CrvKind::Placed { c, r, t } => profile(c, &rg.after(&Rigid { r: *r, t }), tol, losses),
        CrvKind::Opaque => {
            let f = fit_curve(c, t0.min(t1), t0.max(t1), tol);
            losses.add("curve without closed form fitted by a spline", f.dev);
            spline_data(&f.s, rg)
        }
    }
}

/// kind 5 parameters of a B-spline surface
fn spline_surface(k: &BspS, rg: &Rigid) -> Vec<f64> {
    let (nu, nv) = (k.cp.len(), k.cp[0].len());
    let rat = k.cp.iter().flatten().any(|q| q[3] != 1.0);
    let mut d = vec![k.pu as f64, k.pv as f64, nu as f64, nv as f64, rat as u8 as f64];
    d.extend(&k.ku);
    d.extend(&k.kv);
    for q in k.cp.iter().flatten() { d.extend(rg.pt([q[0] / q[3], q[1] / q[3], q[2] / q[3]])); }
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
            let a = 1.0f64.atan2(t.abs());
            Quad::new(6, cat(&[&o, &x, &y, &z, &[a, 0.0, 1.0]]), Inv::Cone { o, x, y, z, su: 1.0, sa: a.sin(), ca: a.cos() })
        }
        SurfKind::Sphere { c, x, y, z, r } => {
            let (o, x, y, z) = frame(c, x, y, z);
            Quad::new(3, cat(&[&o, &mulv(x, r), &mulv(y, r), &mulv(z, r), &[r]]), Inv::Sphere { o, x, y, z, k: r })
        }
        SurfKind::Torus { c, x, y, z, big, r } => {
            let (o, x, y, z) = frame(c, x, y, z);
            Quad::new(4, cat(&[&o, &x, &y, &z, &[big, r]]), Inv::Torus { o, x, y, z, big, r })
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
