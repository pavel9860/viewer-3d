//! Primitive solids as exact B-rep bodies (one closed shell each).
use crate::geom::*;
use crate::nurbs::{ConicC, ExtrS, LineC};
use crate::topo::*;
use std::f64::consts::PI;
use std::sync::Arc;

const TOL: f64 = 1e-9;
const MADE: Origin = Origin { op: 0, src: 0 };

fn line(b: &mut Body, v0: Id<Vertex>, v1: Id<Vertex>) -> Id<Edge> {
    let (p0, p1) = (b.vertices.get(v0).p, b.vertices.get(v1).p);
    b.edges.push(Edge { curve: Some(Arc::new(LineC { o: p0, d: sub(p1, p0) })), v: [v0, v1], t: [0.0, 1.0], tol: TOL, origin: MADE })
}
fn face(b: &mut Body, s: Arc<dyn Surf>, loops: Vec<Vec<(Id<Edge>, bool)>>) -> Id<Face> {
    let loops = loops.into_iter().map(|l| { let coedges = l.into_iter().map(|(edge, sense)| b.coedges.push(Coedge { edge, sense })).collect(); b.loops.push(Loop { coedges }) }).collect();
    b.faces.push(Face { surface: s, sense: true, loops, tol: TOL, origin: MADE })
}

/// axis-aligned box: centre c, half sizes h
pub fn block(c: V, h: V) -> Body {
    let mut b = Body { tol: TOL, ..Default::default() };
    // vertex i: bit k set = +h[k]
    let vs: Vec<Id<Vertex>> = (0..8).map(|i| b.vertices.push(Vertex { p: [0, 1, 2].map(|k| c[k] + if i >> k & 1 == 1 { h[k] } else { -h[k] }), tol: TOL })).collect();
    let mut edges = std::collections::HashMap::new();
    for i in 0..8usize { for k in 0..3 { if i >> k & 1 == 0 { edges.insert((i, i | 1 << k), line(&mut b, vs[i], vs[i | 1 << k])); } } }
    let use_ = |a: usize, z: usize| if a < z { (edges[&(a, z)], true) } else { (edges[&(z, a)], false) };
    let mut faces = vec![];
    for k in 0..3 {
        let (i, j) = ((k + 1) % 3, (k + 2) % 3);
        for side in [0usize, 1] {
            // corners of the face in the (i, j) plane, counter-clockwise seen from outside
            let base = side << k;
            let mut q = [base, base | 1 << i, base | 1 << i | 1 << j, base | 1 << j];
            let (mut a, mut bb) = ([0.0; 3], [0.0; 3]);
            a[i] = 1.0; bb[j] = 1.0;
            if side == 0 { q.reverse(); std::mem::swap(&mut a, &mut bb); }
            let mut o = c;
            o[k] += if side == 1 { h[k] } else { -h[k] };
            let ext = 1.6 * h[i].max(h[j]);
            let lp = (0..4).map(|m| use_(q[m], q[(m + 1) % 4])).collect();
            faces.push(face(&mut b, Arc::new(Plane { o, a, b: bb, ext }), vec![lp]));
        }
    }
    b.shells.push(Shell { faces, closed: true });
    b
}

/// capped cylinder: centre c, radius r, half height h, axes (x, y, z); the seam runs at angle 0 (along x)
pub fn cylinder(c: V, r: f64, h: f64, x: V, y: V, z: V) -> Body {
    let mut b = Body { tol: TOL, ..Default::default() };
    let at = |zz: f64| addv(c, addv(mulv(x, r), mulv(z, zz)));
    let (v0, v1) = (b.vertices.push(Vertex { p: at(-h), tol: TOL }), b.vertices.push(Vertex { p: at(h), tol: TOL }));
    let circle = |b: &mut Body, v: Id<Vertex>, zz: f64| b.edges.push(Edge { curve: Some(Arc::new(ConicC { c: addv(c, mulv(z, zz)), x, y, a: r, b: r })), v: [v, v], t: [0.0, 2.0 * PI], tol: TOL, origin: MADE });
    let (bot, top) = (circle(&mut b, v0, -h), circle(&mut b, v1, h));
    let seam = line(&mut b, v0, v1);
    let lat: Arc<dyn Surf> = Arc::new(Moved { s: Box::new(Cyl { r, h, x, y, z }), r: frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]), t: c });
    let faces = vec![
        face(&mut b, lat, vec![vec![(bot, true), (seam, true), (top, false), (seam, false)]]),
        face(&mut b, Arc::new(Plane { o: addv(c, mulv(z, h)), a: x, b: y, ext: 1.6 * r }), vec![vec![(top, true)]]),
        face(&mut b, Arc::new(Plane { o: addv(c, mulv(z, -h)), a: y, b: x, ext: 1.6 * r }), vec![vec![(bot, false)]]),
    ];
    b.shells.push(Shell { faces, closed: true });
    b
}

/// why a primitive or sweep could not be built
#[derive(Debug, Clone, PartialEq)]
pub struct MakeError(pub String);
impl std::fmt::Display for MakeError { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "{}", self.0) } }
impl std::error::Error for MakeError {}
fn fail<T>(m: impl Into<String>) -> Result<T, MakeError> { Err(MakeError(m.into())) }

fn finite(v: &[f64]) -> bool { v.iter().all(|x| x.is_finite()) }
/// the axes must be unit, mutually orthogonal and right-handed (x × y = z)
fn check_frame(x: V, y: V, z: V) -> Result<(), MakeError> {
    let ok = finite(&[x, y, z].concat()) && [dot(x, x), dot(y, y), dot(z, z)].iter().all(|d| (d - 1.0).abs() < 1e-9)
        && dot(x, y).abs() < 1e-9 && dot(x, z).abs() < 1e-9 && dot(y, z).abs() < 1e-9 && norm(sub(cross(x, y), z)) < 1e-9;
    if ok { Ok(()) } else { fail("axes must be orthonormal and right-handed (x × y = z)") }
}
const WORLD: [V; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
/// the standard surfaces live about the origin and the z axis; `Moved` places them in the frame (x, y, z) at t
fn placed(s: impl Surf + 'static, x: V, y: V, z: V, t: V) -> Arc<dyn Surf> { Arc::new(Moved { s: Box::new(s), r: frame(x, y, z), t }) }
/// circle or arc edge: centre c, circle parameter t = angle from x towards y, t in [0, sweep]
fn arc(b: &mut Body, c: V, x: V, y: V, r: f64, v: [Id<Vertex>; 2], sweep: f64) -> Id<Edge> {
    b.edges.push(Edge { curve: Some(Arc::new(ConicC { c, x, y, a: r, b: r })), v, t: [0.0, sweep], tol: TOL, origin: MADE })
}
fn vertex(b: &mut Body, p: V) -> Id<Vertex> { b.vertices.push(Vertex { p, tol: TOL }) }
/// the two sides of a closed shell are told apart by the surface normal against the wanted outward direction
fn set_sense(b: &mut Body, f: Id<Face>, outward: V, at: V) {
    let s = b.faces.get(f).surface.clone();
    let uv = s.uv_of(at);
    let d = s.ev(uv[0], uv[1]);
    b.faces.get_mut(f).sense = dot(cross(d.u, d.v), outward) > 0.0;
}
/// loop traversed backwards
fn rev(l: Vec<(Id<Edge>, bool)>) -> Vec<(Id<Edge>, bool)> { l.into_iter().rev().map(|(e, s)| (e, !s)).collect() }
/// a cone's apex as a parametric pole (v = 0): the far end of the domain is placed beyond the face so that only
/// the apex counts as a pole
struct Apex(Cone);
impl Surf for Apex {
    fn ev(&self, u: f64, v: f64) -> D2 { self.0.ev(u, v) }
    fn dom(&self) -> [f64; 4] { self.0.dom() }
    fn per_u(&self) -> bool { true }
    fn poles_v(&self) -> bool { true }
    fn implicit(&self, p: V) -> Option<f64> { self.0.implicit(p) }
    fn uv_of(&self, p: V) -> [f64; 2] { self.0.uv_of(p) }
}
/// cone about the z axis with its apex at the origin: radius t·v at height v (t > 0); pointed when `v0` is 0
fn cone_face_surf(t: f64, v0: f64, v1: f64, x: V, y: V, z: V, apex: V) -> Arc<dyn Surf> {
    if v0 <= 0.0 { placed(Apex(Cone { t, v0: 0.0, v1: 2.0 * v1 }), x, y, z, apex) } else { placed(Cone { t, v0, v1 }, x, y, z, apex) }
}

/// sphere, centre c, radius r; poles on the global ±z axis.
/// Two faces on one surface (meridians at longitude 0 and π): a parametric pole needs two different meridians to
/// bound a face, one seam edge used twice would have no area in the parameter plane.
pub fn sphere(c: V, r: f64) -> Result<Body, MakeError> {
    if !(r > 0.0 && finite(&[r, c[0], c[1], c[2]])) { return fail("sphere: radius must be positive and finite"); }
    let mut b = Body { tol: TOL, ..Default::default() };
    let (s, n) = (vertex(&mut b, addv(c, [0.0, 0.0, -r])), vertex(&mut b, addv(c, [0.0, 0.0, r])));
    // meridian: t = 0 at the south pole, π at the north pole, through (±r, 0, 0)
    let (m0, m1) = (arc(&mut b, c, [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], r, [s, n], PI), arc(&mut b, c, [0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], r, [s, n], PI));
    let surf = placed(Sphere { r }, WORLD[0], WORLD[1], WORLD[2], c);
    let faces = vec![face(&mut b, surf.clone(), vec![vec![(m0, true), (m1, false)]]), face(&mut b, surf, vec![vec![(m1, true), (m0, false)]])];
    b.shells.push(Shell { faces, closed: true });
    Ok(b)
}

/// torus: centre c, axis z, major radius `big` > minor radius r. One face, parameters (u, v) = (longitude from x,
/// angle round the tube from the outer equator); the seams are the circle v = 0 (radius big + r, about the axis)
/// and the circle u = 0 (radius r, in the x–z plane), both starting at the vertex (big + r) x.
pub fn torus(c: V, big: f64, r: f64, x: V, y: V, z: V) -> Result<Body, MakeError> {
    if !(r > 0.0 && big > r && finite(&[big, r, c[0], c[1], c[2]])) { return fail("torus: need 0 < r < big, finite"); }
    check_frame(x, y, z)?;
    let mut b = Body { tol: TOL, ..Default::default() };
    let v = vertex(&mut b, addv(c, mulv(x, big + r)));
    let eu = arc(&mut b, c, x, y, big + r, [v, v], 2.0 * PI);
    let ev = arc(&mut b, addv(c, mulv(x, big)), x, z, r, [v, v], 2.0 * PI);
    let f = face(&mut b, placed(Torus { big, r }, x, y, z, c), vec![vec![(eu, true), (ev, true), (eu, false), (ev, false)]]);
    b.shells.push(Shell { faces: vec![f], closed: true });
    Ok(b)
}

/// cone or frustum: the base circle (radius r0) has its centre at c, the top circle (radius r1) at c + h z; axes
/// (x, y, z). r1 or r0 may be 0 (pointed). r0 == r1 is a cylinder and is delegated to `cylinder`.
/// Frustum: one lateral face with a seam line at angle 0. Pointed: two lateral faces split at angles 0 and π so the
/// apex is a pole between two different meridians (as for `sphere`), and the circle is two half circles.
pub fn cone(c: V, r0: f64, r1: f64, h: f64, x: V, y: V, z: V) -> Result<Body, MakeError> {
    if !(r0 >= 0.0 && r1 >= 0.0 && r0.max(r1) > 0.0 && h > 0.0 && finite(&[r0, r1, h, c[0], c[1], c[2]])) { return fail("cone: need radii >= 0 (not both 0) and h > 0, finite"); }
    check_frame(x, y, z)?;
    if r0 == r1 { return Ok(cylinder(addv(c, mulv(z, 0.5 * h)), r0, 0.5 * h, x, y, z)); }
    // local frame: the cone opens along +z' (towards the big end), t > 0, v = distance of a circle's plane from the apex
    let sg = if r1 > r0 { 1.0 } else { -1.0 };
    let (ex, ey, ez) = (x, mulv(y, sg), mulv(z, sg));
    let t = (r1 - r0).abs() / h;
    let apex = addv(c, mulv(z, -sg * r0 / t));
    let end = |k: usize| (addv(c, mulv(z, h * k as f64)), if k == 0 { r0 } else { r1 });
    let (big, small) = if sg > 0.0 { (1, 0) } else { (0, 1) };
    let ((cb, rb), (cs, rs)) = (end(big), end(small));
    let (vb, vs) = (rb / t, rs / t);
    let mut b = Body { tol: TOL, ..Default::default() };
    let faces = if rs > 0.0 {
        let (qb, qs) = (vertex(&mut b, addv(cb, mulv(ex, rb))), vertex(&mut b, addv(cs, mulv(ex, rs))));
        let (eb, es) = (arc(&mut b, cb, ex, ey, rb, [qb, qb], 2.0 * PI), arc(&mut b, cs, ex, ey, rs, [qs, qs], 2.0 * PI));
        let seam = line(&mut b, qs, qb);
        let lat = placed(Cone { t, v0: vs, v1: vb }, ex, ey, ez, apex);
        let ext = 1.6 * rb;
        vec![face(&mut b, lat, vec![vec![(es, true), (seam, true), (eb, false), (seam, false)]]),
             face(&mut b, Arc::new(Plane { o: cb, a: ex, b: ey, ext }), vec![vec![(eb, true)]]),
             face(&mut b, Arc::new(Plane { o: cs, a: ey, b: ex, ext }), vec![vec![(es, false)]])]
    } else {
        let a = vertex(&mut b, apex);
        let q = [vertex(&mut b, addv(cb, mulv(ex, rb))), vertex(&mut b, addv(cb, mulv(ex, -rb)))];
        let h0 = arc(&mut b, cb, ex, ey, rb, [q[0], q[1]], PI);
        let h1 = arc(&mut b, cb, mulv(ex, -1.0), mulv(ey, -1.0), rb, [q[1], q[0]], PI);
        let (m0, m1) = (line(&mut b, a, q[0]), line(&mut b, a, q[1]));
        let lat = cone_face_surf(t, 0.0, vb, ex, ey, ez, apex);
        vec![face(&mut b, lat.clone(), vec![vec![(m1, true), (h0, false), (m0, false)]]),
             face(&mut b, lat, vec![vec![(m0, true), (h1, false), (m1, false)]]),
             face(&mut b, Arc::new(Plane { o: cb, a: ex, b: ey, ext: 1.6 * rb }), vec![vec![(h0, true), (h1, true)]])]
    };
    b.shells.push(Shell { faces, closed: true });
    Ok(b)
}

// ---------------------------------------------------------------------------------------------------------------
// planar profiles, extrusion and revolution

/// 2D segment of a profile loop, ending at `end` (the start is the previous segment's end)
#[derive(Clone, Copy, Debug)]
pub enum Seg {
    Line { end: [f64; 2] },
    /// circular arc about `center`, counter-clockwise or clockwise in the profile's (x, y) frame; end == start
    /// (only as the loop's single segment) is a full circle
    Arc { end: [f64; 2], center: [f64; 2], ccw: bool },
}
impl Seg { fn end(&self) -> [f64; 2] { match *self { Seg::Line { end } | Seg::Arc { end, .. } => end } } }
/// closed loop: start point and segments; the last segment ends at the start
#[derive(Clone, Debug)]
pub struct Ring { pub start: [f64; 2], pub segs: Vec<Seg> }
type P2 = [f64; 2];
fn d2(a: P2, b: P2) -> f64 { (a[0] - b[0]).hypot(a[1] - b[1]) }
/// counter-clockwise angle from direction a to direction b (3D, about the unit normal n)
fn ccw_angle(a: V, b: V, n: V) -> f64 { dot(n, cross(a, b)).atan2(dot(a, b)).rem_euclid(2.0 * PI) }
impl Ring {
    /// closed polygon through the points (in order)
    pub fn polygon(pts: &[P2]) -> Ring { Ring { start: pts[0], segs: (1..=pts.len()).map(|i| Seg::Line { end: pts[i % pts.len()] }).collect() } }
    /// full circle, counter-clockwise, starting at (c.x + r, c.y)
    pub fn circle(c: P2, r: f64) -> Ring { let s = [c[0] + r, c[1]]; Ring { start: s, segs: vec![Seg::Arc { end: s, center: c, ccw: true }] } }
    /// vertex i = start of segment i
    fn verts(&self) -> Vec<P2> { std::iter::once(self.start).chain(self.segs.iter().map(|s| s.end())).take(self.segs.len()).collect() }
    /// the same loop traversed backwards
    fn reversed(&self) -> Ring {
        let vs = self.verts();
        Ring { start: self.start, segs: (0..self.segs.len()).rev().map(|m| match self.segs[m] {
            Seg::Line { .. } => Seg::Line { end: vs[m] },
            Seg::Arc { center, ccw, .. } => Seg::Arc { end: vs[m], center, ccw: !ccw },
        }).collect() }
    }
    /// sweep angle of an arc segment from p to q
    fn sweep(p: P2, q: P2, c: P2, ccw: bool, full: bool) -> f64 {
        if full { return 2.0 * PI; }
        let (a, b) = ((p[1] - c[1]).atan2(p[0] - c[0]), (q[1] - c[1]).atan2(q[0] - c[0]));
        (if ccw { b - a } else { a - b }).rem_euclid(2.0 * PI)
    }
    /// polyline through the loop with arcs sampled finely (validation and orientation only)
    fn poly(&self) -> Vec<P2> {
        let vs = self.verts();
        let n = vs.len();
        let mut out = vec![];
        for (i, s) in self.segs.iter().enumerate() {
            out.push(vs[i]);
            if let Seg::Arc { end, center, ccw } = *s {
                let (p, r) = (vs[i], d2(vs[i], center));
                let sw = Self::sweep(p, end, center, ccw, n == 1);
                let k = (sw / (PI / 64.0)).ceil() as usize;
                let a0 = (p[1] - center[1]).atan2(p[0] - center[0]);
                for j in 1..k { let a = a0 + if ccw { 1.0 } else { -1.0 } * sw * j as f64 / k as f64; out.push([center[0] + r * a.cos(), center[1] + r * a.sin()]); }
            }
        }
        out
    }
    fn area(&self) -> f64 { crate::trim::area(&self.poly()) }
    fn check(&self, what: &str) -> Result<(), MakeError> {
        let vs = self.verts();
        if self.segs.is_empty() || !finite(&self.start) { return fail(format!("{what}: empty or non-finite loop")); }
        if d2(self.segs[self.segs.len() - 1].end(), self.start) > TOL { return fail(format!("{what}: loop is open")); }
        for (i, s) in self.segs.iter().enumerate() {
            let (p, q) = (vs[i], s.end());
            if !finite(&q) { return fail(format!("{what}: non-finite point")); }
            match *s {
                Seg::Line { .. } => if d2(p, q) <= TOL { return fail(format!("{what}: zero-length line")); },
                Seg::Arc { center, .. } => {
                    let (r0, r1) = (d2(p, center), d2(q, center));
                    if !(r0 > TOL && finite(&center) && (r0 - r1).abs() <= 1e-9 * r0.max(1.0)) { return fail(format!("{what}: arc ends are not on one circle about its centre")); }
                    if d2(p, q) <= TOL && self.segs.len() != 1 { return fail(format!("{what}: a full circle must be the loop's only segment")); }
                }
            }
        }
        let pl = self.poly();
        let n = pl.len();
        for i in 0..n { for j in i + 2..n {
            if i == 0 && j == n - 1 { continue; }
            if crate::trim::seg_cross(pl[i], pl[(i + 1) % n], pl[j], pl[(j + 1) % n]).is_some() { return fail(format!("{what}: loop intersects itself")); }
        } }
        if self.area().abs() <= TOL { return fail(format!("{what}: zero area")); }
        Ok(())
    }
}

/// planar profile in the frame (o; x, y) (unit, orthogonal; normal x × y): an outer loop and holes. Orientation of
/// the loops as given does not matter.
#[derive(Clone, Debug)]
pub struct Profile { pub o: V, pub x: V, pub y: V, pub outer: Ring, pub holes: Vec<Ring> }
impl Profile {
    fn normal(&self) -> V { cross(self.x, self.y) }
    fn pt(&self, p: P2) -> V { addv(self.o, addv(mulv(self.x, p[0]), mulv(self.y, p[1]))) }
    fn check(&self) -> Result<(), MakeError> {
        if !finite(&self.o) { return fail("profile: non-finite origin"); }
        check_frame(self.x, self.y, self.normal())?;
        self.outer.check("outer loop")?;
        let (po, rings): (Vec<P2>, Vec<&Ring>) = (self.outer.poly(), self.holes.iter().collect());
        let polys: Vec<Vec<P2>> = rings.iter().map(|h| h.poly()).collect();
        for (i, h) in rings.iter().enumerate() {
            h.check("hole")?;
            if !crate::trim::in_poly(h.start, &po) { return fail("hole lies outside the outer loop"); }
            let cross_ = |a: &[P2], c: &[P2]| (0..a.len()).any(|i| (0..c.len()).any(|j| crate::trim::seg_cross(a[i], a[(i + 1) % a.len()], c[j], c[(j + 1) % c.len()]).is_some()));
            if cross_(&po, &polys[i]) { return fail("hole touches the outer loop"); }
            for k in 0..i { if cross_(&polys[k], &polys[i]) || crate::trim::in_poly(h.start, &polys[k]) || crate::trim::in_poly(rings[k].start, &polys[i]) { return fail("holes touch or nest"); } }
        }
        Ok(())
    }
}

/// rigid motion p' = R p + t (R by rows)
struct Xf { r: [V; 3], t: V }
impl Xf {
    fn translate(t: V) -> Xf { Xf { r: WORLD, t } }
    /// right-handed rotation by `a` about the axis through o with unit direction k
    fn rotation(o: V, k: V, a: f64) -> Xf {
        let (s, c) = a.sin_cos();
        let m = 1.0 - c;
        let r = [[c + k[0] * k[0] * m, k[0] * k[1] * m - k[2] * s, k[0] * k[2] * m + k[1] * s],
                 [k[1] * k[0] * m + k[2] * s, c + k[1] * k[1] * m, k[1] * k[2] * m - k[0] * s],
                 [k[2] * k[0] * m - k[1] * s, k[2] * k[1] * m + k[0] * s, c + k[2] * k[2] * m]];
        let mut x = Xf { r, t: [0.0; 3] };
        x.t = sub(o, x.dir(o));
        x
    }
    fn dir(&self, v: V) -> V { [dot(self.r[0], v), dot(self.r[1], v), dot(self.r[2], v)] }
    fn pt(&self, p: V) -> V { addv(self.dir(p), self.t) }
}

/// a profile segment in 3D: end points, and for an arc its centre, radius and direction about the profile normal
struct Seg3 { p: V, q: V, arc: Option<(V, f64, bool)>, full: bool }
fn seg3s(pr: &Profile, ring: &Ring) -> Vec<Seg3> {
    let vs = ring.verts();
    ring.segs.iter().enumerate().map(|(i, s)| {
        let (p, q) = (pr.pt(vs[i]), pr.pt(s.end()));
        match *s {
            Seg::Line { .. } => Seg3 { p, q, arc: None, full: false },
            Seg::Arc { center, ccw, .. } => Seg3 { p, q, arc: Some((pr.pt(center), d2(vs[i], center), ccw)), full: ring.segs.len() == 1 },
        }
    }).collect()
}
/// the edge of a segment moved by `xf` (profile normal n), and the sense in which it runs from p to q; an arc
/// edge always runs counter-clockwise about n, so a clockwise arc is the edge from q to p used backwards
fn seg_edge(b: &mut Body, s: &Seg3, xf: &Xf, n: V, vp: Id<Vertex>, vq: Id<Vertex>) -> (Id<Edge>, bool) {
    match s.arc {
        None => (b.edges.push(Edge { curve: Some(Arc::new(LineC { o: xf.pt(s.p), d: xf.dir(sub(s.q, s.p)) })), v: [vp, vq], t: [0.0, 1.0], tol: TOL, origin: MADE }), true),
        Some((c, r, ccw)) => {
            let (from, to, vf, vt) = if ccw { (s.p, s.q, vp, vq) } else { (s.q, s.p, vq, vp) };
            let x0 = unit(sub(from, c));
            let sweep = if s.full { 2.0 * PI } else { ccw_angle(x0, sub(to, c), n) };
            (arc(b, xf.pt(c), xf.dir(x0), xf.dir(cross(n, x0)), r, [vf, vt], sweep), ccw)
        }
    }
}
/// profile loops oriented counter-clockwise about `n_out` (outer) and clockwise (holes), for the profile's own
/// normal np
fn oriented(p: &Profile, n_out: V) -> Vec<Ring> {
    let want = dot(n_out, p.normal()).signum();
    std::iter::once((&p.outer, 1.0)).chain(p.holes.iter().map(|h| (h, -1.0))).map(|(r, role)| if r.area().signum() * want * role > 0.0 { r.clone() } else { r.reversed() }).collect()
}
/// 3D bound on the distance of the profile's points from `o`
fn reach(p: &Profile, o: V) -> f64 {
    std::iter::once(&p.outer).chain(p.holes.iter()).flat_map(|r| r.poly()).map(|q| norm(sub(p.pt(q), o))).fold(0.0, f64::max)
}

/// Linear extrusion of a planar profile (outer loop, holes) along d, which must leave the profile plane.
/// Faces: the profile cap (outward normal against d) and its translate; one side face per segment: a plane for a
/// line, a cylinder for an arc when d is normal to the profile, else an extrusion surface. Edges are shared
/// (profile loops, translated loops, one vertical line per vertex).
pub fn extrude(p: &Profile, d: V) -> Result<Body, MakeError> {
    p.check()?;
    let s = dot(d, p.normal());
    if !(finite(&d) && s.abs() > 1e-9 * norm(d)) { return fail("extrude: direction must be finite and leave the profile plane"); }
    let n_out = mulv(p.normal(), s.signum());
    let mut b = Body { tol: TOL, ..Default::default() };
    let ext = 1.6 * (reach(p, p.o) + norm(d));
    let (mut bot, mut top): (Vec<Vec<(Id<Edge>, bool)>>, Vec<Vec<(Id<Edge>, bool)>>) = (vec![], vec![]);
    let mut sides = vec![];
    for ring in oriented(p, n_out) {
        let segs = seg3s(p, &ring);
        let n = segs.len();
        let (bv, tv): (Vec<_>, Vec<_>) = segs.iter().map(|g| (vertex(&mut b, g.p), vertex(&mut b, addv(g.p, d)))).unzip();
        let up: Vec<Id<Edge>> = (0..n).map(|i| b.edges.push(Edge { curve: Some(Arc::new(LineC { o: segs[i].p, d })), v: [bv[i], tv[i]], t: [0.0, 1.0], tol: TOL, origin: MADE })).collect();
        let (xb, xt) = (Xf::translate([0.0; 3]), Xf::translate(d));
        let eb: Vec<_> = (0..n).map(|i| seg_edge(&mut b, &segs[i], &xb, p.normal(), bv[i], bv[(i + 1) % n])).collect();
        let et: Vec<_> = (0..n).map(|i| seg_edge(&mut b, &segs[i], &xt, p.normal(), tv[i], tv[(i + 1) % n])).collect();
        for i in 0..n {
            let g = &segs[i];
            let surf: Arc<dyn Surf> = match g.arc {
                None => { let t = unit(sub(g.q, g.p)); Arc::new(Plane { o: g.p, a: t, b: unit(d), ext }) }
                Some((c, r, _)) if norm(cross(d, p.normal())) <= 1e-12 * norm(d) => {
                    let (ex, ez) = (p.x, n_out);
                    placed(Cyl { r, h: 0.5 * norm(d), x: WORLD[0], y: WORLD[1], z: WORLD[2] }, ex, cross(ez, ex), ez, addv(c, mulv(d, 0.5)))
                }
                Some((c, r, _)) => Arc::new(ExtrS { c: Box::new(ConicC { c, x: p.x, y: p.y, a: r, b: r }), d, u0: 0.0, u1: 2.0 * PI, v0: 0.0, v1: 1.0 }),
            };
            // loop counter-clockwise about the outward normal: profile edge, up, translated edge back, down
            let lp = vec![(eb[i].0, eb[i].1), (up[(i + 1) % n], true), (et[i].0, !et[i].1), (up[i], false)];
            let f = face(&mut b, surf, vec![lp]);
            let (e, sn) = (b.edges.get(eb[i].0), eb[i].1);
            let (m, tan, _) = e.curve.as_ref().unwrap().ev(0.5 * (e.t[0] + e.t[1]));
            let tan = mulv(tan, if sn { 1.0 } else { -1.0 });
            sides.push((f, cross(tan, n_out), addv(m, mulv(d, 0.5))));
        }
        bot.push(eb);
        top.push(et);
    }
    let mut faces: Vec<Id<Face>> = vec![];
    for (f, out, at) in sides { set_sense(&mut b, f, out, at); faces.push(f); }
    // caps: loops counter-clockwise about their outward normal; the profile cap's outward normal is -n_out
    let cap = |b: &mut Body, o: V, out: V, loops: Vec<Vec<(Id<Edge>, bool)>>| {
        let (xa, ya) = (p.x, p.y);
        let f = face(b, Arc::new(Plane { o, a: xa, b: ya, ext }), loops);
        set_sense(b, f, out, o);
        f
    };
    faces.push(cap(&mut b, p.o, mulv(n_out, -1.0), bot.into_iter().map(rev).collect()));
    faces.push(cap(&mut b, addv(p.o, d), n_out, top));
    b.shells.push(Shell { faces, closed: true });
    Ok(b)
}

/// surface carrying a revolved segment, in the axis frame (xa, ya, za at `ao`); (ρ, h) = distance from and height
/// along the axis. Line: cylinder (parallel), plane (perpendicular) or cone (apex on the axis, a parametric pole
/// when an end touches it); arc: sphere (centre on the axis) or torus (centre off the axis, big > r).
fn revolved_surface(g: &Seg3, f: &dyn Fn(V) -> (f64, f64), fr: [V; 3], ao: V, ext: f64, tol: f64) -> Result<Arc<dyn Surf>, MakeError> {
    let [xa, ya, za] = fr;
    let at = |h: f64| addv(ao, mulv(za, h));
    let ((r0, h0), (r1, h1)) = (f(g.p), f(g.q));
    Ok(match g.arc {
        None if (r0 - r1).abs() <= tol => placed(Cyl { r: r0, h: 0.5 * (h1 - h0).abs(), x: WORLD[0], y: WORLD[1], z: WORLD[2] }, xa, ya, za, at(0.5 * (h0 + h1))),
        None if (h0 - h1).abs() <= tol => Arc::new(Plane { o: at(h0), a: xa, b: ya, ext }),
        None => {
            let k = (r1 - r0) / (h1 - h0);
            let ha = h0 - r0 / k;
            let sg = k.signum();
            let (v0, v1) = (sg * (h0 - ha), sg * (h1 - ha));
            let (lo, hi) = (v0.min(v1), v0.max(v1));
            cone_face_surf(k.abs(), if lo <= tol { 0.0 } else { lo }, hi, xa, mulv(ya, sg), mulv(za, sg), at(ha))
        }
        Some((c, r, _)) => {
            let (rc, hc) = f(c);
            if rc.abs() <= tol { placed(Sphere { r }, xa, ya, za, at(hc)) }
            else if rc.abs() > r + tol { placed(Torus { big: rc.abs(), r }, xa, ya, za, at(hc)) }
            else { return fail("revolve: an arc of a spindle or horn torus (centre closer to the axis than its radius) is not supported"); }
        }
    })
}

/// Revolution of a planar profile (outer loop only) about an axis in the profile plane, by `angle` in (0, 2π]
/// (right-handed about axis_d). The profile may touch the axis (poles, apexes, discs) but not cross it.
/// The sweep is cut into equal parts of at most π/2 (4 for a full turn, so no seam edge is used twice by one
/// face and every face stays narrower than half a turn; wider parts, 2π/3 for one, hit runaway refinement in tess): each (part, segment) is one face of an analytic surface
/// (see `revolved_surface`); a vertex off the axis becomes circle arcs, one on the axis a single vertex.
/// Segments lying on the axis make no face. A partial sweep is closed by the profile at both ends (planar caps).
pub fn revolve(p: &Profile, axis_o: V, axis_d: V, angle: f64) -> Result<Body, MakeError> {
    p.check()?;
    if !p.holes.is_empty() { return fail("revolve: profiles with holes are not supported"); }
    if !(finite(&axis_o) && finite(&axis_d) && norm(axis_d) > 0.0 && angle > 0.0 && angle <= 2.0 * PI + 1e-12) { return fail("revolve: need a finite axis and 0 < angle <= 2π"); }
    let (za, np) = (unit(axis_d), p.normal());
    let tol = TOL * reach(p, axis_o).max(1.0);
    if dot(za, np).abs() > 1e-9 || dot(sub(axis_o, p.o), np).abs() > tol { return fail("revolve: the axis must lie in the profile plane"); }
    let rad = |q: V| { let w = sub(q, axis_o); sub(w, mulv(za, dot(w, za))) };
    let samples: Vec<V> = p.outer.poly().iter().map(|&q| p.pt(q)).collect();
    let far = samples.iter().map(|&q| rad(q)).fold([0.0; 3], |a, q| if norm(q) > norm(a) { q } else { a });
    if norm(far) <= tol { return fail("revolve: the profile lies on the axis"); }
    let (xa, ya) = (unit(far), cross(za, unit(far)));
    if samples.iter().any(|&q| dot(rad(q), xa) < -tol) { return fail("revolve: the profile crosses the axis"); }
    // (ρ, h), signed ρ
    let hr = |q: V| (dot(rad(q), xa), dot(sub(q, axis_o), za));
    let ring = oriented(p, ya).remove(0);
    let segs = seg3s(p, &ring);
    let n = segs.len();
    let axis_v: Vec<bool> = segs.iter().map(|g| hr(g.p).0.abs() <= tol).collect();
    let axis_seg = |i: usize| segs[i].arc.is_none() && axis_v[i] && axis_v[(i + 1) % n];
    let full = angle >= 2.0 * PI - 1e-12;
    let m = (angle / (0.5 * PI + 1e-12)).ceil() as usize;
    let ang: Vec<f64> = (0..=m).map(|j| if full && j == m { 2.0 * PI } else { angle * j as f64 / m as f64 }).collect();
    let rot: Vec<Xf> = ang.iter().map(|&a| Xf::rotation(axis_o, za, a)).collect();
    let mut b = Body { tol: TOL, ..Default::default() };
    let on_axis: Vec<Option<Id<Vertex>>> = (0..n).map(|i| axis_v[i].then(|| vertex(&mut b, addv(axis_o, mulv(za, hr(segs[i].p).1))))).collect();
    let mut w: Vec<Vec<Id<Vertex>>> = vec![];
    for j in 0..=m { let row = (0..n).map(|i| on_axis[i].unwrap_or_else(|| if full && j == m { w[0][i] } else { vertex(&mut b, rot[j].pt(segs[i].p)) })).collect(); w.push(row); }
    // profile edges per sweep position; segments on the axis exist once, only to close a partial sweep
    let mut e: Vec<Vec<Option<(Id<Edge>, bool)>>> = vec![];
    for j in 0..=m {
        let row = (0..n).map(|i| {
            if full && j == m { return e[0][i]; }
            if axis_seg(i) && full { return None; }
            if axis_seg(i) && j > 0 { return e[0][i]; }
            Some(seg_edge(&mut b, &segs[i], &rot[j], np, w[j][i], w[j][(i + 1) % n]))
        }).collect();
        e.push(row);
    }
    // circle arcs of the off-axis vertices between consecutive positions
    let circ: Vec<Vec<Option<Id<Edge>>>> = (0..m).map(|j| (0..n).map(|i| {
        if axis_v[i] { return None; }
        let (r, h) = hr(segs[i].p);
        let (s, c) = ang[j].sin_cos();
        Some(arc(&mut b, addv(axis_o, mulv(za, h)), addv(mulv(xa, c), mulv(ya, s)), addv(mulv(xa, -s), mulv(ya, c)), r, [w[j][i], w[j + 1][i]], ang[j + 1] - ang[j]))
    }).collect()).collect();
    let ext = 1.6 * reach(p, axis_o).max(1e-9);
    let mut faces = vec![];
    for i in (0..n).filter(|&i| !axis_seg(i)) {
        let surf = revolved_surface(&segs[i], &hr, [xa, ya, za], axis_o, ext, tol)?;
        let q = (i + 1) % n;
        for j in 0..m {
            let (e0, e1) = (e[j][i].unwrap(), e[j + 1][i].unwrap());
            let mut lp = vec![e0];
            if let Some(c) = circ[j][q] { lp.push((c, true)); }
            lp.push((e1.0, !e1.1));
            if let Some(c) = circ[j][i] { lp.push((c, false)); }
            let f = face(&mut b, surf.clone(), vec![lp]);
            // outward = right of the profile's direction of travel, half a part further round
            let (half, mid) = (Xf::rotation(axis_o, za, 0.5 * (ang[j + 1] - ang[j])), Xf::rotation(axis_o, za, 0.5 * (ang[j] + ang[j + 1])));
            let ed = b.edges.get(e0.0);
            let (pt, tan, _) = ed.curve.as_ref().unwrap().ev(0.5 * (ed.t[0] + ed.t[1]));
            set_sense(&mut b, f, cross(half.dir(mulv(tan, if e0.1 { 1.0 } else { -1.0 })), mid.dir(ya)), half.pt(pt));
            faces.push(f);
        }
    }
    if !full {
        for (j, out, a) in [(0, mulv(ya, -1.0), xa), (m, rot[m].dir(ya), rot[m].dir(xa))] {
            let lp: Vec<_> = (0..n).map(|i| e[j][i].unwrap()).collect();
            let f = face(&mut b, Arc::new(Plane { o: axis_o, a, b: za, ext }), vec![if j == 0 { rev(lp) } else { lp }]);
            set_sense(&mut b, f, out, rot[j].pt(segs[0].p));
            faces.push(f);
        }
    }
    b.shells.push(Shell { faces, closed: true });
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn primitives_pass_the_checker() {
        for b in [block([0.0; 3], [1.0, 2.0, 3.0]), cylinder([0.0; 3], 0.5, 2.0, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0])] {
            let r = crate::check::check(&b, 5, 1);
            assert_eq!(r.violations(), 0, "{r:?}");
        }
    }
}
