//! Geometry of the blend along one edge.
//!
//! Fillet rule: a ball of radius r touches both faces from the free side of a convex edge (from inside the
//! material for a concave one). With outward face normals n1, n2 at an edge point p and sg = +1 convex, -1 concave,
//! the ball centre is `p - sg r (n1 + n2) / (1 + n1·n2)` and it touches face i at `centre + sg r n_i`. This is exact
//! for two planes and for a plane normal to a cylinder's axis (the two offsets do not interact), so the contact
//! curves are the edge's parallel lines or coaxial circles and the blend is a cylinder (plane/plane) or a torus
//! (plane/cylinder). Chamfer rule: the contact points are `p + d m_i`, m_i the in-face direction normal to the
//! edge; the blend is the plane (plane/plane) or cone (plane/cylinder) through the two contact curves.
use kcore::dmath::Det;
use super::curves::TorusV;
use super::{size, unsup, Fail};
use crate::geom::*;
use crate::nurbs::{ConicC, Crv, LineC};
use crate::topo::*;
use std::f64::consts::PI;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub enum Op { Fillet(f64), Chamfer(f64) }
impl Op { pub fn size(self) -> f64 { match self { Op::Fillet(s) | Op::Chamfer(s) => s } } }

/// the edge's carrier: a line along `d`, or a circle about the axis (`c`, `a`) through radial direction `rho` at the
/// reference point; both directions run along the edge
#[derive(Clone, Copy, Debug)]
pub enum Geo { Line { d: V }, Circle { c: V, a: V, rho: V } }
impl Geo {
    pub fn tangent(&self, p: V) -> V {
        match *self { Geo::Line { d } => d, Geo::Circle { c, a, .. } => unit(cross(a, sub(p, c))) }
    }
    /// the curve of the family (parallel lines / coaxial circles, parameter along the edge) through q
    pub fn family(&self, q: V, tiny: f64) -> Result<Arc<dyn Crv>, Fail> {
        Ok(match *self {
            Geo::Line { d } => Arc::new(LineC { o: q, d }),
            Geo::Circle { c, a, rho } => {
                let w = sub(q, c);
                let (h, r) = (dot(w, a), dot(w, rho));
                if r <= tiny { return size("the blend is wider than the cylinder's radius"); }
                Arc::new(ConicC { c: addv(c, mulv(a, h)), x: rho, y: cross(a, rho), a: r, b: r })
            }
        })
    }
}

/// the rolling ball (fillet) or chamfer section at one edge point
pub struct Ball { pub n: [V; 2], pub o: V, pub w: [V; 2], pub q: [V; 2] }

/// frame of a cylindrical fillet: axis point c, z along the edge so that the arc runs from x (contact 1) to
/// contact 2 over the angle theta
#[derive(Clone, Copy)]
pub struct Tube { pub c: V, pub x: V, pub y: V, pub z: V, pub r: f64, pub theta: f64 }

pub struct Blend {
    pub e: Id<Edge>,
    /// f[0] is the face that runs along the edge's direction
    pub f: [Id<Face>; 2],
    /// +1 convex, -1 concave
    pub sg: f64,
    pub op: Op,
    pub geo: Geo,
    pub p0: V,
    /// the edge's two end vertices coincide (a full circle)
    pub closed: bool,
    /// contact curve on f[0], f[1]: parameter along the edge
    pub contact: [Arc<dyn Crv>; 2],
    pub tube: Option<Tube>,
}

/// outward normal of a face at a point of it
pub fn out_normal(b: &Body, f: Id<Face>, p: V) -> V {
    let fc = b.faces.get(f);
    let uv = fc.surface.uv_of(p);
    let d = fc.surface.ev(uv[0], uv[1]);
    let n = unit(cross(d.u, d.v));
    if fc.sense { n } else { mulv(n, -1.0) }
}
fn name(a: Option<Analytic>) -> &'static str {
    match a { Some(Analytic::Plane { .. }) => "plane", Some(Analytic::Sphere { .. }) => "sphere", Some(Analytic::Cylinder { .. }) => "cylinder",
              Some(Analytic::Cone { .. }) => "cone", Some(Analytic::Torus { .. }) => "torus", None => "free-form surface" }
}
/// does the surface normal at `at` point to the hint side
pub(super) fn agrees(s: &dyn Surf, at: V, hint: V) -> bool {
    let uv = s.uv_of(at);
    let d = s.ev(uv[0], uv[1]);
    dot(cross(d.u, d.v), hint) > 0.0
}

impl Blend {
    pub fn new(b: &Body, e: Id<Edge>, uses: &[(Id<Face>, bool)], op: Op, scale: f64) -> Result<Blend, Fail> {
        if uses.len() != 2 || uses[0].0 == uses[1].0 { return Err(super::BlendError::NotTwoFaces(e).into()); }
        if uses[0].1 == uses[1].1 { return unsup("an edge used twice in the same direction (inconsistent orientation)"); }
        let f = if uses[0].1 { [uses[0].0, uses[1].0] } else { [uses[1].0, uses[0].0] };
        let ed = b.edges.get(e);
        let Some(c) = ed.curve.as_ref() else { return unsup("an edge without a curve") };
        let p0 = b.vertices.get(ed.v[0]).p;
        let d = mulv(unit(c.ev(ed.t[0]).1), if ed.t[1] >= ed.t[0] { 1.0 } else { -1.0 });
        let n = [out_normal(b, f[0], p0), out_normal(b, f[1], p0)];
        let cs = dot(n[0], n[1]);
        if cs > 1.0 - 1e-9 { return Err(super::BlendError::Tangent(e).into()); }
        if cs < -1.0 + 1e-9 { return unsup("the two faces fold back onto each other (zero dihedral angle)"); }
        let sg = if dot(unit(cross(n[0], d)), n[1]) < 0.0 { 1.0 } else { -1.0 };
        let (sa, sb) = (b.faces.get(f[0]).surface.analytic(), b.faces.get(f[1]).surface.analytic());
        let geo = match (sa, sb) {
            (Some(Analytic::Plane { .. }), Some(Analytic::Plane { .. })) => {
                if norm(cross(d, unit(cross(n[0], n[1])))) > 1e-6 { return unsup("a curved edge between two planes"); }
                Geo::Line { d }
            }
            (Some(Analytic::Plane { n: np, .. }), Some(Analytic::Cylinder { o, axis, r })) | (Some(Analytic::Cylinder { o, axis, r }), Some(Analytic::Plane { n: np, .. })) => {
                if norm(cross(np, axis)) > 1e-9 { return unsup("a plane/cylinder edge where the plane is not normal to the axis"); }
                let cc = addv(o, mulv(axis, dot(sub(p0, o), axis)));
                if (norm(sub(p0, cc)) - r).abs() > 1e-6 * (1.0 + r) { return unsup("a plane/cylinder edge that is not the cylinder's circle"); }
                let rho = unit(sub(p0, cc));
                Geo::Circle { c: cc, a: if dot(cross(axis, rho), d) > 0.0 { axis } else { mulv(axis, -1.0) }, rho }
            }
            _ => return unsup(format!("a blend between a {} and a {}", name(sa), name(sb))),
        };
        let mut bl = Blend { e, f, sg, op, geo, p0, closed: ed.v[0] == ed.v[1], contact: [Arc::new(LineC { o: p0, d }), Arc::new(LineC { o: p0, d })], tube: None };
        let ball = bl.ball(b, p0);
        let tiny = 1e-9 * scale;
        bl.contact = [bl.geo.family(ball.q[0], tiny)?, bl.geo.family(ball.q[1], tiny)?];
        if let (Op::Fillet(r), Geo::Line { d }) = (op, geo) {
            let theta = dot(ball.w[0], ball.w[1]).clamp(-1.0, 1.0).dacos();
            let z = if dot(cross(ball.w[0], ball.w[1]), d) > 0.0 { d } else { mulv(d, -1.0) };
            bl.tube = Some(Tube { c: ball.o, x: ball.w[0], y: cross(z, ball.w[0]), z, r, theta });
        }
        Ok(bl)
    }

    /// which of the two faces `f` is
    pub fn side(&self, f: Id<Face>) -> usize { (f != self.f[0]) as usize }

    pub fn ball(&self, b: &Body, p: V) -> Ball {
        let n = [out_normal(b, self.f[0], p), out_normal(b, self.f[1], p)];
        let w = [mulv(n[0], self.sg), mulv(n[1], self.sg)];
        match self.op {
            Op::Fillet(r) => {
                let o = sub(p, mulv(addv(n[0], n[1]), self.sg * r / (1.0 + dot(n[0], n[1]))));
                Ball { n, o, w, q: [addv(o, mulv(w[0], r)), addv(o, mulv(w[1], r))] }
            }
            Op::Chamfer(d) => {
                let t = self.geo.tangent(p);
                let m = [unit(cross(n[0], t)), unit(cross(t, n[1]))];
                Ball { n, o: p, w, q: [addv(p, mulv(m[0], d)), addv(p, mulv(m[1], d))] }
            }
        }
    }

    /// the blend face's surface and whether the face normal agrees with the surface normal
    pub fn surface(&self, b: &Body, scale: f64) -> Result<(Arc<dyn Surf>, bool), Fail> {
        let bl = self.ball(b, self.p0);
        let hint = addv(bl.n[0], bl.n[1]);
        let world = frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let moved = |s: Box<dyn Surf>, x: V, y: V, z: V, t: V| -> Arc<dyn Surf> { Arc::new(Moved { s, r: frame(x, y, z), t }) };
        let (s, mid): (Arc<dyn Surf>, V) = match (self.op, self.geo) {
            (Op::Fillet(r), Geo::Line { .. }) => {
                let t = self.tube.unwrap();
                (Arc::new(Moved { s: Box::new(Cyl { r, h: scale, x: t.x, y: t.y, z: t.z }), r: world, t: t.c }), addv(bl.o, mulv(unit(addv(bl.w[0], bl.w[1])), r)))
            }
            (Op::Fillet(r), Geo::Circle { c, a, rho }) => {
                let tc = addv(c, mulv(a, dot(sub(bl.o, c), a)));
                let big = dot(sub(bl.o, tc), rho);
                if big <= 1e-9 * scale { return size("the fillet is wider than the cylinder's radius"); }
                let ang = |w: V| dot(w, a).datan2(dot(w, rho));
                let (v0, v1) = (ang(bl.w[0]), ang(bl.w[1]));
                let dv = (v1 - v0 + PI).rem_euclid(2.0 * PI) - PI;
                (moved(Box::new(TorusV { big, r, shift: v0 + 0.5 * dv - PI }), rho, cross(a, rho), a, tc), addv(bl.o, mulv(unit(addv(bl.w[0], bl.w[1])), r)))
            }
            (Op::Chamfer(_), Geo::Line { d }) => (Arc::new(Plane { o: bl.q[0], a: d, b: sub(bl.q[1], bl.q[0]), ext: 2.0 * scale }), mulv(addv(bl.q[0], bl.q[1]), 0.5)),
            (Op::Chamfer(_), Geo::Circle { c, a, rho }) => {
                let (z, rd) = (|q: V| dot(sub(q, c), a), |q: V| dot(sub(q, c), rho));
                let (dz, dr) = (z(bl.q[1]) - z(bl.q[0]), rd(bl.q[1]) - rd(bl.q[0]));
                if dz.abs() < 1e-12 * scale || dr.abs() < 1e-12 * scale { return unsup("a chamfer whose cone degenerates to a plane or cylinder"); }
                let za = z(bl.q[0]) - rd(bl.q[0]) * dz / dr;
                let up = if z(bl.q[0]) > za { a } else { mulv(a, -1.0) };
                let h: Vec<f64> = bl.q.iter().map(|&q| (z(q) - za).abs()).collect();
                let cone = Cone { t: (dr / dz).abs(), v0: h[0].min(h[1]), v1: h[0].max(h[1]) };
                (moved(Box::new(cone), rho, cross(up, rho), up, addv(c, mulv(a, za))), mulv(addv(bl.q[0], bl.q[1]), 0.5))
            }
        };
        let sense = agrees(s.as_ref(), mid, hint);
        Ok((s, sense))
    }
}
