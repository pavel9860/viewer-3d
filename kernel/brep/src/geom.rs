//! Vectors, the parametric surface interface and the analytic surfaces of the kernel.
use std::sync::Arc;
use kcore::dmath::Det;
use std::f64::consts::PI;

pub type V = [f64; 3];
pub fn sub(a: V, b: V) -> V { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
pub fn addv(a: V, b: V) -> V { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
pub fn mulv(a: V, s: f64) -> V { [a[0] * s, a[1] * s, a[2] * s] }
pub fn dot(a: V, b: V) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
pub fn cross(a: V, b: V) -> V { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
pub fn norm(a: V) -> f64 { dot(a, a).sqrt() }
pub fn unit(a: V) -> V { mulv(a, 1.0 / norm(a)) }

/// Point with first and second partial derivatives.
pub struct D2 { pub p: V, pub u: V, pub v: V, pub uu: V, pub uv: V, pub vv: V }

/// Closed-form description of an elementary surface as a point set (the parameterisation is not part of it).
/// Axes and normals are unit vectors; `Cone::half_angle` is the angle between the axis and the surface lines,
/// with the apex at `apex` and the surface on the side `axis` points to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Analytic {
    Plane { o: V, n: V },
    Sphere { c: V, r: f64 },
    Cylinder { o: V, axis: V, r: f64 },
    Cone { apex: V, axis: V, half_angle: f64 },
    Torus { c: V, axis: V, big: f64, r: f64 },
}
impl Analytic {
    /// the same surface after the rigid motion p -> rot(p) + t (`rot` linear, orthonormal)
    pub fn moved(self, rot: impl Fn(V) -> V, t: V) -> Analytic {
        let pt = |p: V| addv(rot(p), t);
        match self {
            Analytic::Plane { o, n } => Analytic::Plane { o: pt(o), n: rot(n) },
            Analytic::Sphere { c, r } => Analytic::Sphere { c: pt(c), r },
            Analytic::Cylinder { o, axis, r } => Analytic::Cylinder { o: pt(o), axis: rot(axis), r },
            Analytic::Cone { apex, axis, half_angle } => Analytic::Cone { apex: pt(apex), axis: rot(axis), half_angle },
            Analytic::Torus { c, axis, big, r } => Analytic::Torus { c: pt(c), axis: rot(axis), big, r },
        }
    }
}

pub trait Surf: Send + Sync {
    fn ev(&self, u: f64, v: f64) -> D2;
    /// `ev` to first order: the point and the first derivatives (the second ones left zero), where that is cheaper;
    /// for checks that need the tangent plane only
    fn ev1(&self, u: f64, v: f64) -> D2 { self.ev(u, v) }
    /// the point of `ev(u, v)`, without derivatives (searches evaluate many points)
    fn point(&self, u: f64, v: f64) -> V { self.ev(u, v).p }
    /// [u0, u1, v0, v1]
    fn dom(&self) -> [f64; 4];
    fn per_u(&self) -> bool { false }
    fn per_v(&self) -> bool { false }
    /// parameter periods in u and v (0: not periodic); a point repeats at every multiple
    fn periods(&self) -> [f64; 2] { [0.0, 0.0] }
    /// which ends of the v range ([v0, v1]) are parametric poles (degenerate points: a sphere's poles, a cone's apex),
    /// not edges: a curve reaching one continues on the opposite meridian (v mirrored about the end, u + half a period)
    fn poles(&self) -> [bool; 2] { [false, false] }
    /// unsigned distance from the implicit equation (analytic surfaces only)
    fn implicit(&self, _p: V) -> Option<f64> { None }
    /// parameters of a point on (or near) the surface
    fn uv_of(&self, p: V) -> [f64; 2];
    /// grid cells per direction for the closest-point search: enough to resolve every patch of a piecewise surface
    fn cells(&self) -> [usize; 2] { [24, 24] }
    /// the points at the parameters `us` x `vs` (row i = u i, column j = v j); a surface that evaluates a grid cheaper
    /// than point by point (a spline reuses the basis of each parameter) overrides it, with the same points
    fn grid(&self, us: &[f64], vs: &[f64]) -> Vec<V> { us.iter().flat_map(|&u| vs.iter().map(move |&v| self.point(u, v))).collect() }
    /// closed form of elementary surfaces (lets intersections skip the general tracer)
    fn analytic(&self) -> Option<Analytic> { None }
    /// what the surface is, for writers (no default: a new surface states its form, or `Opaque`)
    fn kind(&self) -> SurfKind<'_>;
}

/// Closed form of a surface for the writers. Every form but `Opaque` and `Placed` describes the point set exactly;
/// the orientation is the surface's own `Su x Sv`: the elementary forms (a plane: `a x b`; the others: away from the
/// axis or centre) and the spline, extrusion and revolution forms carry it with their parametrizations as documented,
/// so a writer keeps a face's `sense` unless it has to reorder the parameters (a mirrored revolution).
pub enum SurfKind<'a> {
    /// o + u a + v b
    Plane { o: V, a: V, b: V },
    /// o + r (cos u x + sin u y) + v z, (x, y, z) orthonormal
    Cylinder { o: V, x: V, y: V, z: V, r: f64 },
    /// apex + v (t (cos u x + sin u y) + z): both nappes, t != 0
    Cone { apex: V, x: V, y: V, z: V, t: f64 },
    /// c + r (cos v (cos u x + sin u y) + sin v z)
    Sphere { c: V, x: V, y: V, z: V, r: f64 },
    /// c + (big + r cos v) (cos u x + sin u y) + r sin v z
    Torus { c: V, x: V, y: V, z: V, big: f64, r: f64 },
    /// a torus whose parameters are the angles times su and sv (not R and r)
    TorusScaled { c: V, x: V, y: V, z: V, big: f64, r: f64, su: f64, sv: f64 },
    Bezier(&'a Bez),
    Bspline(&'a crate::nurbs::BspS),
    /// c(u) + v d
    Extrusion { c: &'a dyn crate::nurbs::Crv, d: V },
    /// the profile `c` turned by u about the axis through `a` along the unit vector `z`
    Revolution { c: &'a dyn crate::nurbs::Crv, a: V, z: V },
    /// `s` after the rigid motion p -> R p + t
    Placed { s: &'a dyn Surf, r: &'a [V; 3], t: V },
    /// no closed form: a writer fits a spline and reports the deviation
    Opaque,
}

/// rigid motion p -> R p + t (R by rows, orthonormal)
#[derive(Clone, Copy, Debug)]
pub struct Rigid { pub r: [V; 3], pub t: V }
impl Rigid {
    pub const ID: Rigid = Rigid { r: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3] };
    pub fn pt(&self, p: V) -> V { addv(rot(&self.r, p), self.t) }
    pub fn dir(&self, d: V) -> V { rot(&self.r, d) }
    /// the motion applying `inner` first, then `self`
    pub fn after(&self, inner: &Rigid) -> Rigid {
        let cols = |j: usize| [inner.r[0][j], inner.r[1][j], inner.r[2][j]];
        let c = [self.dir(cols(0)), self.dir(cols(1)), self.dir(cols(2))];
        Rigid { r: [[c[0][0], c[1][0], c[2][0]], [c[0][1], c[1][1], c[2][1]], [c[0][2], c[1][2], c[2][2]]], t: self.pt(inner.t) }
    }
    /// +1 for a rotation, -1 for a reflection
    pub fn handed(&self) -> f64 { dot(self.r[0], cross(self.r[1], self.r[2])).signum() }
}

pub struct Plane { pub o: V, pub a: V, pub b: V, pub ext: f64 }
impl Surf for Plane {
    fn ev(&self, u: f64, v: f64) -> D2 { D2 { p: addv(self.o, addv(mulv(self.a, u), mulv(self.b, v))), u: self.a, v: self.b, uu: [0.0; 3], uv: [0.0; 3], vv: [0.0; 3] } }
    fn dom(&self) -> [f64; 4] { [-self.ext, self.ext, -self.ext, self.ext] }
    fn implicit(&self, p: V) -> Option<f64> { let n = unit(cross(self.a, self.b)); Some(dot(sub(p, self.o), n).abs()) }
    fn analytic(&self) -> Option<Analytic> { Some(Analytic::Plane { o: self.o, n: unit(cross(self.a, self.b)) }) }
    fn kind(&self) -> SurfKind<'_> { SurfKind::Plane { o: self.o, a: self.a, b: self.b } }
    fn uv_of(&self, p: V) -> [f64; 2] {
        let d = sub(p, self.o);
        let (aa, ab, bb) = (dot(self.a, self.a), dot(self.a, self.b), dot(self.b, self.b));
        let (r1, r2) = (dot(d, self.a), dot(d, self.b));
        let det = aa * bb - ab * ab;
        [(bb * r1 - ab * r2) / det, (aa * r2 - ab * r1) / det]
    }
}

/// cylinder about the origin: p = r cos u x + r sin u y + v z
pub struct Cyl { pub r: f64, pub h: f64, pub x: V, pub y: V, pub z: V }
impl Surf for Cyl {
    fn ev(&self, u: f64, v: f64) -> D2 {
        let (s, c) = u.dsin_cos();
        let radial = addv(mulv(self.x, self.r * c), mulv(self.y, self.r * s));
        D2 { p: addv(radial, mulv(self.z, v)), u: addv(mulv(self.x, -self.r * s), mulv(self.y, self.r * c)), v: self.z, uu: mulv(radial, -1.0), uv: [0.0; 3], vv: [0.0; 3] }
    }
    fn dom(&self) -> [f64; 4] { [0.0, 2.0 * PI, -self.h, self.h] }
    fn per_u(&self) -> bool { true }
    fn implicit(&self, p: V) -> Option<f64> { let q = [dot(p, self.x), dot(p, self.y)]; Some(((q[0] * q[0] + q[1] * q[1]).sqrt() - self.r).abs()) }
    fn analytic(&self) -> Option<Analytic> { Some(Analytic::Cylinder { o: [0.0; 3], axis: unit(self.z), r: self.r }) }
    fn kind(&self) -> SurfKind<'_> { SurfKind::Cylinder { o: [0.0; 3], x: self.x, y: self.y, z: self.z, r: self.r } }
    fn uv_of(&self, p: V) -> [f64; 2] { [dot(p, self.y).datan2(dot(p, self.x)).rem_euclid(2.0 * PI), dot(p, self.z)] }
}

pub struct Sphere { pub r: f64 }
impl Surf for Sphere {
    fn ev(&self, u: f64, v: f64) -> D2 {
        let (su, cu, sv, cv, r) = (u.dsin(), u.dcos(), v.dsin(), v.dcos(), self.r);
        D2 { p: [r * cv * cu, r * cv * su, r * sv], u: [-r * cv * su, r * cv * cu, 0.0], v: [-r * sv * cu, -r * sv * su, r * cv],
             uu: [-r * cv * cu, -r * cv * su, 0.0], uv: [r * sv * su, -r * sv * cu, 0.0], vv: [-r * cv * cu, -r * cv * su, -r * sv] }
    }
    fn dom(&self) -> [f64; 4] { [0.0, 2.0 * PI, -PI / 2.0, PI / 2.0] }
    fn per_u(&self) -> bool { true }
    fn poles(&self) -> [bool; 2] { [true, true] }
    fn implicit(&self, p: V) -> Option<f64> { Some((norm(p) - self.r).abs()) }
    fn analytic(&self) -> Option<Analytic> { Some(Analytic::Sphere { c: [0.0; 3], r: self.r }) }
    fn kind(&self) -> SurfKind<'_> { SurfKind::Sphere { c: [0.0; 3], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0], r: self.r } }
    fn uv_of(&self, p: V) -> [f64; 2] { [p[1].datan2(p[0]).rem_euclid(2.0 * PI), (p[2] / norm(p).max(1e-300)).clamp(-1.0, 1.0).dasin()] }
}

pub struct Torus { pub big: f64, pub r: f64 }
impl Surf for Torus {
    fn ev(&self, u: f64, v: f64) -> D2 {
        let (su, cu, sv, cv) = (u.dsin(), u.dcos(), v.dsin(), v.dcos());
        let w = self.big + self.r * cv;
        D2 { p: [w * cu, w * su, self.r * sv], u: [-w * su, w * cu, 0.0], v: [-self.r * sv * cu, -self.r * sv * su, self.r * cv],
             uu: [-w * cu, -w * su, 0.0], uv: [self.r * sv * su, -self.r * sv * cu, 0.0], vv: [-self.r * cv * cu, -self.r * cv * su, -self.r * sv] }
    }
    fn dom(&self) -> [f64; 4] { [0.0, 2.0 * PI, 0.0, 2.0 * PI] }
    fn per_u(&self) -> bool { true }
    fn per_v(&self) -> bool { true }
    fn implicit(&self, p: V) -> Option<f64> { Some(self.side(p).2) }
    fn analytic(&self) -> Option<Analytic> { (self.r <= self.big).then_some(Analytic::Torus { c: [0.0; 3], axis: [0.0, 0.0, 1.0], big: self.big, r: self.r }) }
    fn kind(&self) -> SurfKind<'_> { SurfKind::Torus { c: [0.0; 3], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0], big: self.big, r: self.r } }
    fn uv_of(&self, p: V) -> [f64; 2] { let (s, w, _) = self.side(p); [(s * p[1]).datan2(s * p[0]).rem_euclid(2.0 * PI), p[2].datan2(w).rem_euclid(2.0 * PI)] }
}
impl Torus {
    /// (side, w, distance to the tube circle): with r > big (spindle torus) the radius big + r cos v goes negative, so a
    /// point at distance rho from the axis is also reached at u + pi (side -1)
    fn side(&self, p: V) -> (f64, f64, f64) {
        let rho = (p[0] * p[0] + p[1] * p[1]).sqrt();
        let at = |s: f64| { let w = s * rho - self.big; (s, w, ((w * w + p[2] * p[2]).sqrt() - self.r).abs()) };
        let a = at(1.0);
        if self.r > self.big { let b = at(-1.0); if b.2 < a.2 { return b; } }
        a
    }
}

/// double cone with apex at the origin: p = v (t cos u, t sin u, 1), v in [v0, v1]; v < 0 is the nappe of the other side
pub struct Cone { pub t: f64, pub v0: f64, pub v1: f64 }
impl Surf for Cone {
    fn ev(&self, u: f64, v: f64) -> D2 {
        let (su, cu, t) = (u.dsin(), u.dcos(), self.t);
        D2 { p: [v * t * cu, v * t * su, v], u: [-v * t * su, v * t * cu, 0.0], v: [t * cu, t * su, 1.0], uu: [-v * t * cu, -v * t * su, 0.0], uv: [-t * su, t * cu, 0.0], vv: [0.0; 3] }
    }
    fn dom(&self) -> [f64; 4] { [0.0, 2.0 * PI, self.v0, self.v1] }
    fn per_u(&self) -> bool { true }
    fn implicit(&self, p: V) -> Option<f64> { let a = self.t.abs().datan(); Some(((p[0] * p[0] + p[1] * p[1]).sqrt() * a.dcos() - p[2].abs() * a.dsin()).abs()) }
    /// apex at the origin; for v < 0 the surface lies on the -z nappe (v0 < 0 < v1 would span both nappes)
    fn analytic(&self) -> Option<Analytic> { (self.v0 >= 0.0 || self.v1 <= 0.0).then(|| Analytic::Cone { apex: [0.0; 3], axis: if self.v1 <= 0.0 { [0.0, 0.0, -1.0] } else { [0.0, 0.0, 1.0] }, half_angle: self.t.abs().datan() }) }
    /// the nappe where v t < 0 is the same surface at u + pi
    fn uv_of(&self, p: V) -> [f64; 2] { let s = if p[2] * self.t < 0.0 { -1.0 } else { 1.0 }; [(s * p[1]).datan2(s * p[0]).rem_euclid(2.0 * PI), p[2]] }
    /// the apex (v = 0) is a pole when it is an end of the range
    fn poles(&self) -> [bool; 2] { [self.v0 == 0.0 && self.v1 > 0.0, self.v1 == 0.0 && self.v0 < 0.0] }
    fn kind(&self) -> SurfKind<'_> { SurfKind::Cone { apex: [0.0; 3], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0], t: self.t } }
}

/// bicubic Bezier patch on [0,1]^2
pub struct Bez { pub cp: [[f64; 3]; 16] }
pub fn bern(t: f64) -> [f64; 4] { let s = 1.0 - t; [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t] }
pub fn dbern(t: f64) -> [f64; 4] { let s = 1.0 - t; [-3.0 * s * s, 3.0 * s * s - 6.0 * s * t, 6.0 * s * t - 3.0 * t * t, 3.0 * t * t] }
fn ddbern(t: f64) -> [f64; 4] { let s = 1.0 - t; [6.0 * s, -12.0 * s + 6.0 * t, 6.0 * s - 12.0 * t, 6.0 * t] }
impl Surf for Bez {
    fn ev(&self, u: f64, v: f64) -> D2 {
        let (b0u, b1u, b2u, b0v, b1v, b2v) = (bern(u), dbern(u), ddbern(u), bern(v), dbern(v), ddbern(v));
        let mut d = D2 { p: [0.0; 3], u: [0.0; 3], v: [0.0; 3], uu: [0.0; 3], uv: [0.0; 3], vv: [0.0; 3] };
        for i in 0..4 { for j in 0..4 {
            let c = self.cp[i * 4 + j];
            for k in 0..3 {
                d.p[k] += b0u[i] * b0v[j] * c[k]; d.u[k] += b1u[i] * b0v[j] * c[k]; d.v[k] += b0u[i] * b1v[j] * c[k];
                d.uu[k] += b2u[i] * b0v[j] * c[k]; d.uv[k] += b1u[i] * b1v[j] * c[k]; d.vv[k] += b0u[i] * b2v[j] * c[k];
            }
        } }
        d
    }
    fn dom(&self) -> [f64; 4] { [0.0, 1.0, 0.0, 1.0] }
    fn uv_of(&self, p: V) -> [f64; 2] { uv_newton(self, p) }
    fn kind(&self) -> SurfKind<'_> { SurfKind::Bezier(self) }
}

/// rigid placement of any surface: p' = R p + t (R given by rows)
pub struct Moved { pub s: Box<dyn Surf>, pub r: [V; 3], pub t: V }
/// rotation (rows) applied to a direction
pub fn rot(r: &[V; 3], a: V) -> V { [dot(r[0], a), dot(r[1], a), dot(r[2], a)] }
/// inverse of p -> R p + t (R orthonormal)
pub fn rot_inv(r: &[V; 3], t: V, p: V) -> V { let q = sub(p, t); [r[0][0] * q[0] + r[1][0] * q[1] + r[2][0] * q[2], r[0][1] * q[0] + r[1][1] * q[1] + r[2][1] * q[2], r[0][2] * q[0] + r[1][2] * q[1] + r[2][2] * q[2]] }
impl Moved {
    fn rot(&self, a: V) -> V { rot(&self.r, a) }
    fn inv(&self, p: V) -> V { rot_inv(&self.r, self.t, p) }
}
/// a shared surface used where an owned one is expected (e.g. `Moved` of a body's face surface)
impl Surf for std::sync::Arc<dyn Surf> {
    fn ev1(&self, u: f64, v: f64) -> D2 { (**self).ev1(u, v) }
    fn point(&self, u: f64, v: f64) -> V { (**self).point(u, v) }
    fn ev(&self, u: f64, v: f64) -> D2 { (**self).ev(u, v) }
    fn dom(&self) -> [f64; 4] { (**self).dom() }
    fn per_u(&self) -> bool { (**self).per_u() }
    fn per_v(&self) -> bool { (**self).per_v() }
    fn periods(&self) -> [f64; 2] { (**self).periods() }
    fn poles(&self) -> [bool; 2] { (**self).poles() }
    fn implicit(&self, p: V) -> Option<f64> { (**self).implicit(p) }
    fn uv_of(&self, p: V) -> [f64; 2] { (**self).uv_of(p) }
    fn analytic(&self) -> Option<Analytic> { (**self).analytic() }
    fn kind(&self) -> SurfKind<'_> { (**self).kind() }
}
impl Surf for Moved {
    fn ev1(&self, u: f64, v: f64) -> D2 { let d = self.s.ev1(u, v); D2 { p: addv(self.rot(d.p), self.t), u: self.rot(d.u), v: self.rot(d.v), uu: [0.0; 3], uv: [0.0; 3], vv: [0.0; 3] } }
    fn point(&self, u: f64, v: f64) -> V { addv(self.rot(self.s.point(u, v)), self.t) }
    fn ev(&self, u: f64, v: f64) -> D2 {
        let d = self.s.ev(u, v);
        D2 { p: addv(self.rot(d.p), self.t), u: self.rot(d.u), v: self.rot(d.v), uu: self.rot(d.uu), uv: self.rot(d.uv), vv: self.rot(d.vv) }
    }
    fn dom(&self) -> [f64; 4] { self.s.dom() }
    fn per_u(&self) -> bool { self.s.per_u() }
    fn per_v(&self) -> bool { self.s.per_v() }
    fn periods(&self) -> [f64; 2] { self.s.periods() }
    fn poles(&self) -> [bool; 2] { self.s.poles() }
    fn implicit(&self, p: V) -> Option<f64> { self.s.implicit(self.inv(p)) }
    fn analytic(&self) -> Option<Analytic> { self.s.analytic().map(|a| a.moved(|d| self.rot(d), self.t)) }
    fn uv_of(&self, p: V) -> [f64; 2] { self.s.uv_of(self.inv(p)) }
    fn kind(&self) -> SurfKind<'_> { SurfKind::Placed { s: self.s.as_ref(), r: &self.r, t: self.t } }
}
/// a surface restricted to a parameter window (e.g. the box of a face): a periodic direction stays periodic only
/// when the window spans the whole period; poles stay poles only when the window reaches them
pub struct Window<'a> { pub s: &'a dyn Surf, pub dom: [f64; 4] }
impl<'a> Window<'a> {
    /// window [u0, u1, v0, v1] clipped to the surface domain in bounded directions
    pub fn new(s: &'a dyn Surf, w: [f64; 4]) -> Self {
        let d = s.dom();
        let full = |k: usize, per: bool| per && w[2 * k + 1] - w[2 * k] >= d[2 * k + 1] - d[2 * k];
        let mut dom = w;
        for k in 0..2 {
            let per = if k == 0 { s.per_u() } else { s.per_v() };
            if full(k, per) || !per { dom[2 * k] = w[2 * k].max(d[2 * k]); dom[2 * k + 1] = w[2 * k + 1].min(d[2 * k + 1]); }
            if full(k, per) { dom[2 * k] = d[2 * k]; dom[2 * k + 1] = d[2 * k + 1]; }
        }
        Window { s, dom }
    }
}
impl Surf for Window<'_> {
    fn ev(&self, u: f64, v: f64) -> D2 { self.s.ev(u, v) }
    fn point(&self, u: f64, v: f64) -> V { self.s.point(u, v) }
    fn ev1(&self, u: f64, v: f64) -> D2 { self.s.ev1(u, v) }
    fn dom(&self) -> [f64; 4] { self.dom }
    fn per_u(&self) -> bool { self.s.per_u() && self.dom[0] <= self.s.dom()[0] && self.dom[1] >= self.s.dom()[1] }
    fn per_v(&self) -> bool { self.s.per_v() && self.dom[2] <= self.s.dom()[2] && self.dom[3] >= self.s.dom()[3] }
    fn poles(&self) -> [bool; 2] { let (p, d) = (self.s.poles(), self.s.dom()); [p[0] && self.dom[2] <= d[2], p[1] && self.dom[3] >= d[3]] }
    fn periods(&self) -> [f64; 2] { let p = self.s.periods(); [if self.per_u() { p[0] } else { 0.0 }, if self.per_v() { p[1] } else { 0.0 }] }
    fn implicit(&self, p: V) -> Option<f64> { self.s.implicit(p) }
    fn analytic(&self) -> Option<Analytic> { self.s.analytic() }
    fn kind(&self) -> SurfKind<'_> { self.s.kind() }
    /// the global inverse, moved by whole periods to the copy nearest the window
    fn uv_of(&self, p: V) -> [f64; 2] {
        let mut q = self.s.uv_of(p);
        let d = self.s.dom();
        for k in 0..2 {
            if !(if k == 0 { self.s.per_u() } else { self.s.per_v() }) { continue; }
            let per = d[2 * k + 1] - d[2 * k];
            let mid = 0.5 * (self.dom[2 * k] + self.dom[2 * k + 1]);
            q[k] -= ((q[k] - mid) / per).round() * per;
        }
        q
    }
}
/// rows of the rotation whose columns are the given axes
pub fn frame(x: V, y: V, z: V) -> [V; 3] { [[x[0], y[0], z[0]], [x[1], y[1], z[1]], [x[2], y[2], z[2]]] }

/// closest-point parameters for surfaces without a closed-form inverse: grid search, then Newton from the best local
/// minima of the grid distance (a sheet folded close to the point, or a long thin ribbon, has several basins and the
/// nearest node alone can lie in the wrong one)
const STARTS: usize = 12;
pub fn uv_newton(s: &dyn Surf, p: V) -> [f64; 2] {
    let d = s.dom();
    let [nu, nv] = s.cells();
    let us: Vec<f64> = (0..=nu).map(|i| d[0] + (d[1] - d[0]) * i as f64 / nu as f64).collect();
    let vs: Vec<f64> = (0..=nv).map(|j| d[2] + (d[3] - d[2]) * j as f64 / nv as f64).collect();
    let at = |i: usize, j: usize| (us[i], vs[j]);
    let dist: Vec<f64> = s.grid(&us, &vs).into_iter().map(|q| norm(sub(q, p))).collect();
    let g = |i: usize, j: usize| dist[i * (nv + 1) + j];
    let mut minima: Vec<(f64, usize, usize)> = Vec::new();
    for i in 0..=nu { for j in 0..=nv {
        let c = g(i, j);
        let lower = (i.saturating_sub(1)..=(i + 1).min(nu)).all(|a| (j.saturating_sub(1)..=(j + 1).min(nv)).all(|b| g(a, b) >= c));
        if lower { minima.push((c, i, j)); }
    } }
    minima.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best = (f64::MAX, [d[0], d[2]]);
    for &(_, i, j) in minima.iter().take(STARTS) {
        let (u, v) = at(i, j);
        let uv = uv_refine(s, p, [u, v]);
        let e = norm(sub(s.point(uv[0], uv[1]), p));
        if e < best.0 { best = (e, uv); }
        if e < 1e-9 * (1.0 + norm(p)) { break; }
    }
    best.1
}
/// Closest-point iteration from a starting guess, clamped to the domain. Gauss-Newton first (first derivatives only:
/// the second-order terms are scaled by the residual, which is ~0 for a point on the surface, and the NURBS first-order
/// evaluation is far cheaper); the full Newton step when that does not settle.
pub fn uv_refine(s: &dyn Surf, p: V, g: [f64; 2]) -> [f64; 2] {
    match refine_steps(s, p, g, false, 30) { (uv, true) => uv, _ => refine_steps(s, p, g, true, 60).0 }
}
fn refine_steps(s: &dyn Surf, p: V, g: [f64; 2], second: bool, max: usize) -> ([f64; 2], bool) {
    let d = s.dom();
    let (mut u, mut v) = (g[0], g[1]);
    for _ in 0..max {
        let e = if second { s.ev(u, v) } else { s.ev1(u, v) };
        let r = sub(e.p, p);
        let (f1, f2) = (dot(r, e.u), dot(r, e.v));
        let (a11, a12, a22) = if second { (dot(e.u, e.u) + dot(r, e.uu), dot(e.u, e.v) + dot(r, e.uv), dot(e.v, e.v) + dot(r, e.vv)) } else { (dot(e.u, e.u), dot(e.u, e.v), dot(e.v, e.v)) };
        let det = a11 * a22 - a12 * a12;
        if !(det.abs() > 1e-300) { return ([u, v], true); }
        let (du, dv) = ((a22 * f1 - a12 * f2) / det, (a11 * f2 - a12 * f1) / det);
        // periodic parameters wrap, bounded ones clamp to the domain
        let lim = |x: f64, lo: f64, hi: f64, per: bool| if per { lo + (x - lo).rem_euclid(hi - lo) } else { x.clamp(lo, hi) };
        let (nu, nv) = (lim(u - du, d[0], d[1], s.per_u()), lim(v - dv, d[2], d[3], s.per_v()));
        // converged when the step is at rounding level relative to the parameters (an absolute 1e-16 is below one
        // ulp of parameters ~ 10 and never held: every call ran all 60 iterations)
        let done = (nu - u).abs() + (nv - v).abs() <= 4.0 * f64::EPSILON * (1.0 + u.abs() + v.abs());
        u = nu; v = nv;
        if done { return ([u, v], true); }
    }
    ([u, v], false)
}
/// parameters of p continuing from a nearby point's parameters (walking along a curve on the surface): Newton from
/// the guess for surfaces without a closed-form inverse, the global inverse when that fails or for analytic surfaces
pub fn uv_from(s: &dyn Surf, p: V, guess: Option<[f64; 2]>, tol: f64) -> [f64; 2] {
    if let (Some(g), None) = (guess, s.implicit(p)) {
        let uv = uv_refine(s, p, g);
        if norm(sub(s.point(uv[0], uv[1]), p)) <= tol { return uv; }
    }
    s.uv_of(p)
}
pub fn dist(s: &dyn Surf, p: V) -> f64 { s.implicit(p).unwrap_or_else(|| { let uv = s.uv_of(p); norm(sub(s.ev(uv[0], uv[1]).p, p)) }) }

pub fn diff(f: impl Fn(f64, f64) -> V, u: f64, v: f64) -> D2 {
    let (hu, hv) = (1e-5 * (1.0 + u.abs()), 1e-5 * (1.0 + v.abs()));
    let p = f(u, v);
    let (pu, mu, pv, mv) = (f(u + hu, v), f(u - hu, v), f(u, v + hv), f(u, v - hv));
    let (pp, pm, mp, mm) = (f(u + hu, v + hv), f(u + hu, v - hv), f(u - hu, v + hv), f(u - hu, v - hv));
    let second = |a: V, b: V, h: f64| mulv(sub(addv(a, b), mulv(p, 2.0)), 1.0 / (h * h));
    D2 { p, u: mulv(sub(pu, mu), 0.5 / hu), v: mulv(sub(pv, mv), 0.5 / hv), uu: second(pu, mu, hu), uv: mulv(sub(addv(pp, mm), addv(pm, mp)), 0.25 / (hu * hv)), vv: second(pv, mv, hv) }
}

/// p = base(u, v) + d unit(Su x Sv)
pub struct CgmOffset { pub base: Arc<dyn Surf>, pub d: f64 }
impl Surf for CgmOffset {
    fn ev(&self, u: f64, v: f64) -> D2 {
        // where the base surface is singular (a collapsed edge, a pole) Su x Sv vanishes: its normal is the limit from inside
        let d = self.base.dom();
        let toward = [0.5 * (d[0] + d[1]), 0.5 * (d[2] + d[3])];
        let base = |q: [f64; 2]| self.base.ev(q[0], q[1]);
        let at = |u: f64, v: f64| {
            let e = base([u, v]);
            let n = crate::mesh_attr::surface_normal(&base, [u, v], toward).unwrap_or([f64::NAN; 3]);
            addv(e.p, mulv(n, self.d))
        };
        diff(at, u, v)
    }
    fn dom(&self) -> [f64; 4] { self.base.dom() }
    fn periods(&self) -> [f64; 2] { self.base.periods() }
    fn uv_of(&self, p: V) -> [f64; 2] { uv_newton(self, p) }
    fn kind(&self) -> SurfKind<'_> { SurfKind::Opaque }
}

