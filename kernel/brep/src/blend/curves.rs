//! Curves and surfaces that only blends need: the section of a cylinder by a plane, a torus whose parameter window
//! is moved, the nearest crossing of two curves, parameters next to a known one.
use kcore::dmath::Det;
use crate::geom::*;
use crate::nurbs::{t_of, Crv, CrvKind, Form};
use std::f64::consts::PI;

/// section of the circular cylinder (axis point `c`, orthonormal frame x, y, z, radius r) by the plane (`po`, `pn`),
/// parameterized by the cylinder's own angle: p(φ) = c + r (cos φ x + sin φ y) + h(φ) z, h chosen to lie in the plane.
/// An ellipse (a circle when the plane is normal to the axis); the angle makes the arc between two contact
/// lines of a blend the plain interval [0, θ].
pub struct CylSec { pub c: V, pub x: V, pub y: V, pub z: V, pub r: f64, pub po: V, pub pn: V }
impl Crv for CylSec {
    fn ev(&self, t: f64) -> (V, V, V) {
        let (s, c) = t.dsin_cos();
        let k = dot(self.pn, self.z);
        let rad = |a: f64, b: f64| addv(mulv(self.x, self.r * a), mulv(self.y, self.r * b));
        let (q, dq, ddq) = (rad(c, s), rad(-s, c), rad(-c, -s));
        let h = (dot(self.pn, sub(self.po, self.c)) - dot(self.pn, q)) / k;
        let lift = |w: V, h: f64| addv(w, mulv(self.z, h));
        (addv(self.c, lift(q, h)), lift(dq, -dot(self.pn, dq) / k), lift(ddq, -dot(self.pn, ddq) / k))
    }
    fn range(&self) -> (f64, f64) { (0.0, 2.0 * PI) }
    fn periodic(&self) -> bool { true }
    fn param_of(&self, p: V) -> Option<f64> { let q = sub(p, self.c); Some(dot(q, self.y).datan2(dot(q, self.x)).rem_euclid(2.0 * PI)) }
    /// c + h0 z + r cos t (x - (n.x / k) z) + r sin t (y - (n.y / k) z): an ellipse with conjugate semi-diameters
    fn kind(&self) -> CrvKind<'_> {
        let k = dot(self.pn, self.z);
        let h0 = dot(self.pn, sub(self.po, self.c)) / k;
        let (ex, ey) = (sub(self.x, mulv(self.z, dot(self.pn, self.x) / k)), sub(self.y, mulv(self.z, dot(self.pn, self.y) / k)));
        CrvKind::Form(Form::Conic { c: addv(self.c, mulv(self.z, h0)), x: unit(ex), y: unit(ey), a: self.r * norm(ex), b: self.r * norm(ey) })
    }
}

/// torus with its tube angle measured from `shift`: lets a face that spans the outer equator sit inside one period
pub struct TorusV { pub big: f64, pub r: f64, pub shift: f64 }
impl TorusV { fn t(&self) -> Torus { Torus { big: self.big, r: self.r } } }
impl Surf for TorusV {
    fn ev(&self, u: f64, v: f64) -> D2 { self.t().ev(u, v + self.shift) }
    fn dom(&self) -> [f64; 4] { self.t().dom() }
    fn per_u(&self) -> bool { true }
    fn per_v(&self) -> bool { true }
    fn implicit(&self, p: V) -> Option<f64> { self.t().implicit(p) }
    fn analytic(&self) -> Option<Analytic> { self.t().analytic() }
    fn kind(&self) -> SurfKind<'_> { SurfKind::Torus { c: [0.0; 3], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0], big: self.big, r: self.r } }
    fn uv_of(&self, p: V) -> [f64; 2] { let q = self.t().uv_of(p); [q[0], (q[1] - self.shift).rem_euclid(2.0 * PI)] }
}

/// parameter of the point of `c` nearest to `p`, moved by whole periods next to `near`
pub fn t_near(c: &dyn Crv, p: V, near: f64) -> f64 {
    let t = t_of(c, p);
    if !c.periodic() { return t; }
    let (a, b) = c.range();
    t - ((t - near) / (b - a)).round() * (b - a)
}

/// the crossing of two curves nearest to `guess` (Gauss-Newton on |c1(s) - c2(t)|); None unless they meet within
/// 1e-9 relative
pub fn meet(c1: &dyn Crv, c2: &dyn Crv, guess: V) -> Option<V> {
    let (mut s, mut t) = (t_of(c1, guess), t_of(c2, guess));
    for _ in 0..40 {
        let ((p, d1, _), (q, d2, _)) = (c1.ev(s), c2.ev(t));
        let f = sub(p, q);
        let (a, b, c) = (dot(d1, d1), -dot(d1, d2), dot(d2, d2));
        let (g1, g2) = (dot(d1, f), -dot(d2, f));
        let det = a * c - b * b;
        if !(det.abs() > 1e-14 * a * c) { return None; }
        let (ds, dt) = ((c * g1 - b * g2) / det, (a * g2 - b * g1) / det);
        s -= ds; t -= dt;
        if ds.abs() + dt.abs() < 1e-15 * (1.0 + s.abs() + t.abs()) { break; }
    }
    let (p, q) = (c1.point(s), c2.point(t));
    (norm(sub(p, q)) <= 1e-9 * (1.0 + norm(p))).then(|| mulv(addv(p, q), 0.5))
}
