//! Closed-form intersection of elementary surfaces (plane, sphere, cylinder, cone, torus).
//!
//! Two families have a closed form with only lines and conics:
//! - coaxial surfaces of revolution (a plane is one about any of its normal lines, a sphere about any line through
//!   its centre): their meridians in the (ρ, z) half-plane are lines and circles, and every transversal crossing
//!   of the two meridians is one circle about the common axis;
//! - plane ∩ plane (a line), plane ∩ cylinder (two lines when the plane is parallel to the axis, an ellipse when
//!   oblique) and parallel cylinders (lines).
//!
//! Every other pair, and every tangential, coincident or degenerate configuration (meridians touching, a crossing
//! on the axis, coincident surfaces), returns `None` so the general tracer handles it.
//! Curves are clipped to both surfaces' parameter domains (bisection to the boundary). Each piece keeps its exact
//! curve (a line or a conic) and a sampling of it within `TOPO_REL` of its size, for the topology steps.
use kcore::dmath::Det;
use crate::geom::*;
use crate::nurbs::{ConicC, Crv, LineC};
use crate::trim::TOPO_REL;
use std::f64::consts::PI;
use std::sync::Arc;

/// a piece of an intersection curve inside both surfaces: the exact curve (parameters of its closed form), points
/// on it in parameter order (the first and last are the piece's ends; a closed curve repeats its first point) and
/// the sampling's chordal tolerance
pub struct Cut { pub crv: Arc<dyn Crv>, pub pts: Vec<V>, pub closed: bool, pub sag: f64 }

/// relative tolerance for parallel/perpendicular directions and coincident axes
const EPS: f64 = 1e-12;
/// sine of the crossing angle below which a crossing counts as tangential
const TANGENT: f64 = 1e-6;

/// p(t) = c + x cos t + y sin t (t over a full period; `brk`: parameters where the curve meets another curve of the
/// same pair), or p(t) = c + t d (a line)
#[derive(Clone, Debug)]
enum Exact { Conic { c: V, x: V, y: V, brk: Vec<f64> }, Line { o: V, d: V } }

/// intersection curves of two bounded surfaces, if both are elementary and the case has a closed form
pub fn intersect(a: &dyn Surf, b: &dyn Surf) -> Option<Vec<Cut>> {
    let (qa, qb) = (a.analytic()?, b.analytic()?);
    let exact = coaxial(qa, qb).or_else(|| pairwise(qa, qb)).or_else(|| pairwise(qb, qa))?;
    Some(exact.into_iter().flat_map(|e| clip(e, a, b)).collect())
}

/// whether two elementary surfaces are the same point set within `tol` (same plane with either normal; same sphere,
/// cylinder, torus; same cone on the same nappe): their intersection is the whole surface, not curves
pub fn coincident(a: Analytic, b: Analytic, tol: f64) -> bool {
    let (near, same_dir) = (|x: f64, y: f64| (x - y).abs() <= tol, |a: V, b: V| norm(cross(a, b)) < 1e-9);
    let at = |p: V, q: V| norm(sub(p, q)) <= tol;
    match (a, b) {
        (Analytic::Plane { o, n }, Analytic::Plane { o: p, n: m }) => same_dir(n, m) && dot(n, sub(p, o)).abs() <= tol,
        (Analytic::Sphere { c, r }, Analytic::Sphere { c: d, r: s }) => at(c, d) && near(r, s),
        (Analytic::Cylinder { o, axis, r }, Analytic::Cylinder { o: p, axis: b, r: s }) => same_dir(axis, b) && off_axis(p, o, axis) <= tol && near(r, s),
        (Analytic::Cone { apex, axis, half_angle }, Analytic::Cone { apex: q, axis: b, half_angle: h }) => at(apex, q) && same_dir(axis, b) && dot(axis, b) > 0.0 && (half_angle - h).abs() <= 1e-9,
        (Analytic::Torus { c, axis, big, r }, Analytic::Torus { c: d, axis: b, big: g, r: s }) => at(c, d) && same_dir(axis, b) && near(big, g) && near(r, s),
        _ => false,
    }
}

fn perp_frame(a: V) -> (V, V) {
    let h = if a[0].abs() < 0.6 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let e1 = unit(cross(a, h));
    (e1, cross(a, e1))
}
fn parallel(a: V, b: V) -> bool { norm(cross(a, b)) < EPS }
/// distance of p from the line through o along unit a
fn off_axis(p: V, o: V, a: V) -> f64 { norm(cross(sub(p, o), a)) }
fn size(q: Analytic) -> f64 {
    match q { Analytic::Plane { o, .. } => norm(o), Analytic::Sphere { c, r } => norm(c) + r, Analytic::Cylinder { o, r, .. } => norm(o) + r,
              Analytic::Cone { apex, .. } => norm(apex), Analytic::Torus { c, big, r, .. } => norm(c) + big + r }.max(1.0)
}

// ---------------- coaxial surfaces of revolution ----------------

/// the axis a surface is a revolution about: one fixed line, any line along a direction, any line through a point
enum Axis { Line(V, V), Dir(V), Point(V) }
fn axis(q: Analytic) -> Axis {
    match q {
        Analytic::Plane { n, .. } => Axis::Dir(n),
        Analytic::Sphere { c, .. } => Axis::Point(c),
        Analytic::Cylinder { o, axis, .. } => Axis::Line(o, axis),
        Analytic::Cone { apex, axis, .. } => Axis::Line(apex, axis),
        Analytic::Torus { c, axis, big, r } => if r < big { Axis::Line(c, axis) } else { Axis::Dir([0.0; 3]) }, // spindle: none
    }
}
fn common_axis(qa: Analytic, qb: Analytic, tol: f64) -> Option<(V, V)> {
    let ok = |a: V| norm(a) > 0.5;
    match (axis(qa), axis(qb)) {
        (Axis::Line(o, a), Axis::Line(p, b)) => (parallel(a, b) && off_axis(p, o, a) < tol).then_some((o, a)),
        (Axis::Line(o, a), Axis::Dir(n)) | (Axis::Dir(n), Axis::Line(o, a)) => (ok(n) && parallel(a, n)).then_some((o, a)),
        (Axis::Line(o, a), Axis::Point(c)) | (Axis::Point(c), Axis::Line(o, a)) => (off_axis(c, o, a) < tol).then_some((o, a)),
        (Axis::Dir(n), Axis::Point(c)) | (Axis::Point(c), Axis::Dir(n)) => ok(n).then_some((c, n)),
        (Axis::Point(c), Axis::Point(d)) => (norm(sub(d, c)) > tol).then(|| (c, unit(sub(d, c)))),
        (Axis::Dir(_), Axis::Dir(_)) => None,
    }
}

/// meridian in the (ρ, z) plane: a line (a half-line from `p` when `half`) or a circle
#[derive(Clone, Copy)]
enum Mer { Line { p: [f64; 2], d: [f64; 2], half: bool }, Circle { c: [f64; 2], r: f64 } }
fn meridian(q: Analytic, o: V, a: V) -> Mer {
    let z = |p: V| dot(sub(p, o), a);
    match q {
        Analytic::Plane { o: po, .. } => Mer::Line { p: [0.0, z(po)], d: [1.0, 0.0], half: false },
        Analytic::Sphere { c, r } => Mer::Circle { c: [0.0, z(c)], r },
        Analytic::Cylinder { r, .. } => Mer::Line { p: [r, 0.0], d: [0.0, 1.0], half: false },
        Analytic::Cone { apex, axis, half_angle } => {
            let s = dot(axis, a).signum();
            Mer::Line { p: [0.0, z(apex)], d: [half_angle.dsin(), s * half_angle.dcos()], half: true }
        }
        Analytic::Torus { c, big, r, .. } => Mer::Circle { c: [big, z(c)], r },
    }
}
fn cross2(a: [f64; 2], b: [f64; 2]) -> f64 { a[0] * b[1] - a[1] * b[0] }
fn tangent(m: Mer, p: [f64; 2]) -> [f64; 2] {
    match m { Mer::Line { d, .. } => d, Mer::Circle { c, r } => [-(p[1] - c[1]) / r, (p[0] - c[0]) / r] }
}
fn on(m: Mer, p: [f64; 2], tol: f64) -> bool {
    match m { Mer::Line { p: o, d, half } => !half || (p[0] - o[0]) * d[0] + (p[1] - o[1]) * d[1] >= -tol, Mer::Circle { .. } => true }
}
/// crossings of two curves in a plane; None when they coincide or touch. `meridian`: the plane is the (ρ, z) half-plane
/// of surfaces of revolution (ρ ≥ 0; a crossing on the axis is a point, not a circle), else a whole plane
fn crossings(m: Mer, n: Mer, tol: f64, meridian: bool) -> Option<Vec<[f64; 2]>> {
    let line_circle = |p: [f64; 2], d: [f64; 2], c: [f64; 2], r: f64| -> Option<Vec<[f64; 2]>> {
        let w = [p[0] - c[0], p[1] - c[1]];
        let (b, cc) = (w[0] * d[0] + w[1] * d[1], w[0] * w[0] + w[1] * w[1] - r * r);
        let disc = b * b - cc;
        if disc.abs() <= 2.0 * tol * r { return None; } // touching (or coincident within tolerance)
        if disc < 0.0 { return Some(vec![]); }
        let s = disc.sqrt();
        Some([-b - s, -b + s].iter().map(|t| [p[0] + t * d[0], p[1] + t * d[1]]).collect())
    };
    let pts = match (m, n) {
        (Mer::Line { p, d, .. }, Mer::Line { p: q, d: e, .. }) => {
            let den = cross2(d, e);
            if den.abs() < TANGENT { return None; } // parallel: none or coincident; the tracer decides
            let t = cross2([q[0] - p[0], q[1] - p[1]], e) / den;
            vec![[p[0] + t * d[0], p[1] + t * d[1]]]
        }
        (Mer::Line { p, d, .. }, Mer::Circle { c, r }) | (Mer::Circle { c, r }, Mer::Line { p, d, .. }) => line_circle(p, d, c, r)?,
        (Mer::Circle { c, r }, Mer::Circle { c: e, r: s }) => {
            let dd = norm([e[0] - c[0], e[1] - c[1], 0.0]);
            if dd < tol || (dd - (r + s)).abs() < tol || (dd - (r - s).abs()).abs() < tol { return None; }
            if dd > r + s || dd < (r - s).abs() { return Some(vec![]); }
            let x = (dd * dd + r * r - s * s) / (2.0 * dd);
            let h = (r * r - x * x).max(0.0).sqrt();
            let (u, v) = ([(e[0] - c[0]) / dd, (e[1] - c[1]) / dd], [-(e[1] - c[1]) / dd, (e[0] - c[0]) / dd]);
            [h, -h].iter().map(|&k| [c[0] + x * u[0] + k * v[0], c[1] + x * u[1] + k * v[1]]).collect()
        }
    };
    let mut out = vec![];
    for p in pts {
        if !(on(m, p, tol) && on(n, p, tol)) || (meridian && p[0] < -tol) { continue; } // other nappe, or the mirrored half-plane
        if meridian && p[0] <= tol { return None; } // crossing on the axis: a point (apex, pole), not a circle
        if cross2(tangent(m, p), tangent(n, p)).abs() < TANGENT { return None; }
        out.push(p);
    }
    Some(out)
}
fn coaxial(qa: Analytic, qb: Analytic) -> Option<Vec<Exact>> {
    let tol = EPS * (size(qa) + size(qb));
    let (o, a) = common_axis(qa, qb, tol)?;
    let (e1, e2) = perp_frame(a);
    let pts = crossings(meridian(qa, o, a), meridian(qb, o, a), tol, true)?;
    Some(pts.into_iter().map(|[r, z]| Exact::Conic { c: addv(o, mulv(a, z)), x: mulv(e1, r), y: mulv(e2, r), brk: vec![] }).collect())
}

// ---------------- plane/plane, plane/cylinder, parallel cylinders ----------------

fn pairwise(qa: Analytic, qb: Analytic) -> Option<Vec<Exact>> {
    let tol = EPS * (size(qa) + size(qb));
    match (qa, qb) {
        (Analytic::Plane { o, n }, Analytic::Plane { o: p, n: m }) => {
            let d = cross(n, m);
            if norm(d) < TANGENT { return None; }
            // point on both planes closest to the origin: x = α n + β m + γ d with n.x = n.o, m.x = m.p, d.x = 0
            let (hn, hm, nm) = (dot(n, o), dot(m, p), dot(n, m));
            let det = 1.0 - nm * nm;
            let (al, be) = ((hn - nm * hm) / det, (hm - nm * hn) / det);
            Some(vec![Exact::Line { o: addv(mulv(n, al), mulv(m, be)), d: unit(d) }])
        }
        (Analytic::Plane { o, n }, Analytic::Cylinder { o: c, axis, r }) => {
            let na = dot(n, axis);
            if na.abs() < EPS {
                let d = dot(n, sub(c, o)); // signed distance of the axis from the plane
                // tangent: the plane touches the cylinder along one ruling, the line of contact
                if (d.abs() - r).abs() <= tol { return Some(vec![Exact::Line { o: sub(c, mulv(n, d)), d: axis }]); }
                if d.abs() > r { return Some(vec![]); }
                let foot = sub(c, mulv(n, d));
                let side = mulv(unit(cross(axis, n)), (r * r - d * d).sqrt());
                return Some([1.0, -1.0].iter().map(|s| Exact::Line { o: addv(foot, mulv(side, *s)), d: axis }).collect());
            }
            // oblique: p = c + r (cos t e1 + sin t e2) + s(t) axis with n.(p - o) = 0
            let (e1, e2) = perp_frame(axis);
            let s0 = dot(n, sub(o, c)) / na;
            let lift = |e: V| sub(mulv(e, r), mulv(axis, r * dot(n, e) / na));
            Some(vec![Exact::Conic { c: addv(c, mulv(axis, s0)), x: lift(e1), y: lift(e2), brk: vec![] }])
        }
        (Analytic::Cylinder { o, axis, r }, Analytic::Cylinder { o: p, axis: b, r: s }) if parallel(axis, b) => {
            // circles in the plane through o perpendicular to the axis
            let (e1, e2) = perp_frame(axis);
            let w = sub(p, o);
            let m = Mer::Circle { c: [0.0, 0.0], r };
            let n = Mer::Circle { c: [dot(w, e1), dot(w, e2)], r: s };
            let pts = crossings(m, n, tol, false)?;
            Some(pts.into_iter().map(|q| Exact::Line { o: addv(o, addv(mulv(e1, q[0]), mulv(e2, q[1]))), d: axis }).collect())
        }
        // a plane through the axis of a torus: the two circles of the meridian sections
        (Analytic::Plane { o, n }, Analytic::Torus { c, axis, big, r }) => {
            if !(r < big) || dot(n, axis).abs() > EPS || dot(n, sub(c, o)).abs() > tol { return None; }
            let e = unit(cross(n, axis));
            Some([1.0, -1.0].iter().map(|s| Exact::Conic { c: addv(c, mulv(e, s * big)), x: mulv(e, r), y: mulv(axis, r), brk: vec![] }).collect())
        }
        // equal cylinders with intersecting axes: two ellipses in the bisecting planes, meeting at two branch points
        (Analytic::Cylinder { o, axis: a, r }, Analytic::Cylinder { o: p, axis: b, r: s }) => {
            let ab = cross(a, b);
            let n2 = dot(ab, ab);
            if n2.sqrt() < TANGENT || (r - s).abs() > tol { return None; }
            let w = sub(p, o);
            if dot(w, ab).abs() / n2.sqrt() > tol { return None; }
            let centre = addv(o, mulv(a, dot(cross(w, b), ab) / n2));
            let nn = unit(ab);
            let mut out = vec![];
            for d in [sub(a, b), addv(a, b)] {
                for e in pairwise(Analytic::Plane { o: centre, n: unit(d) }, Analytic::Cylinder { o, axis: a, r })? {
                    let Exact::Conic { c, x, y, .. } = e else { return None };
                    let k = ConicC { c, x: unit(x), y: unit(y), a: norm(x), b: norm(y) };
                    let brk = [1.0, -1.0].iter().filter_map(|sg| k.param_of(addv(centre, mulv(nn, sg * r)))).collect();
                    out.push(Exact::Conic { c, x, y, brk });
                }
            }
            Some(out)
        }
        _ => None,
    }
}

// ---------------- clipping and sampling ----------------

/// membership in a surface's parameter domain; periodic directions (and v between poles) are unbounded
struct Dom<'a> { s: &'a dyn Surf, d: [f64; 4], free: [bool; 3] }
impl<'a> Dom<'a> {
    /// free: u periodic; v unbounded below (periodic or a pole there); v unbounded above
    fn new(s: &'a dyn Surf) -> Self { let p = s.poles(); Dom { s, d: s.dom(), free: [s.per_u(), s.per_v() || p[0], s.per_v() || p[1]] } }
    fn inside(&self, p: V) -> bool {
        let q = self.s.uv_of(p);
        (self.free[0] || (q[0] >= self.d[0] && q[0] <= self.d[1])) && (self.free[1] || q[1] >= self.d[2]) && (self.free[2] || q[1] <= self.d[3])
    }
}
impl Dom<'_> {
    /// the parameter interval of the curve `at` over [l, h] inside the domain, when the surface's (u, v) is affine along
    /// it (a line on a plane, or along a ruling: checked at the midpoint and quarter points), else None
    fn line_interval(&self, at: &dyn Fn(f64) -> V, l: f64, h: f64) -> Option<(f64, f64)> {
        let q = |s: f64| self.s.uv_of(at(l + (h - l) * s));
        let (q0, q1) = (q(0.0), q(1.0));
        let scale = (q1[0] - q0[0]).abs() + (q1[1] - q0[1]).abs() + q0[0].abs() + q0[1].abs() + 1.0;
        for s in [0.25, 0.5, 0.75] {
            let m = q(s);
            if (0..2).any(|k| (m[k] - (q0[k] + (q1[k] - q0[k]) * s)).abs() > 1e-9 * scale) { return None; }
        }
        // s in [0, 1] with lo <= q0[k] + (q1[k] - q0[k]) s <= hi for each bounded coordinate
        let (mut s0, mut s1) = (0.0f64, 1.0f64);
        let bounds = [(0, !self.free[0], self.d[0], !self.free[0], self.d[1]), (1, !self.free[1], self.d[2], !self.free[2], self.d[3])];
        for (k, has_lo, lo, has_hi, hi) in bounds {
            let dq = q1[k] - q0[k];
            if dq.abs() < 1e-300 {
                if (has_lo && q0[k] < lo) || (has_hi && q0[k] > hi) { return Some((l, l)); }
                continue;
            }
            for (has, bound, below) in [(has_lo, lo, true), (has_hi, hi, false)] {
                if !has { continue; }
                let sb = (bound - q0[k]) / dq;
                // `below`: q >= bound; increasing q (dq > 0) keeps s >= sb
                if below == (dq > 0.0) { s0 = s0.max(sb) } else { s1 = s1.min(sb) }
            }
        }
        Some((l + (h - l) * s0, l + (h - l) * s1))
    }
}
/// parameter range of a line that covers both bounded surfaces (their sampled boxes, widened by one cell)
fn line_range(o: V, d: V, a: &dyn Surf, b: &dyn Surf) -> (f64, f64) {
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for s in [a, b] {
        let dm = s.dom();
        let n = 8;
        let pts: Vec<V> = (0..=n).flat_map(|i| (0..=n).map(move |j| (i, j))).map(|(i, j)| {
            s.ev(dm[0] + (dm[1] - dm[0]) * i as f64 / n as f64, dm[2] + (dm[3] - dm[2]) * j as f64 / n as f64).p
        }).collect();
        let cell = pts.windows(2).map(|w| norm(sub(w[1], w[0]))).fold(0.0, f64::max);
        let ts = pts.iter().map(|p| dot(sub(*p, o), d));
        let (l, h) = ts.fold((f64::MAX, f64::MIN), |(l, h), t| (l.min(t), h.max(t)));
        lo = lo.min(l - cell);
        hi = hi.max(h + cell);
    }
    (lo, hi)
}
/// the curve's pieces inside both surfaces' domains. A conic with branch parameters is cut there (curves of one
/// pair meet at those points: the pieces must share their ends).
fn clip(e: Exact, a: &dyn Surf, b: &dyn Surf) -> Vec<Cut> {
    let (crv, sag): (Arc<dyn Crv>, f64) = match e {
        Exact::Conic { c, x, y, .. } => (Arc::new(ConicC { c, x: unit(x), y: unit(y), a: norm(x), b: norm(y) }), TOPO_REL * norm(x).max(norm(y))),
        Exact::Line { o, d } => (Arc::new(LineC { o, d }), 0.0),
    };
    let at = |t: f64| crv.point(t);
    let (da, db) = (Dom::new(a), Dom::new(b));
    let ins = |t: f64| { let p = at(t); da.inside(p) && db.inside(p) };
    // boundary between an inside and an outside parameter, the inside side kept
    let edge = |mut tin: f64, mut tout: f64| { for _ in 0..60 { let m = 0.5 * (tin + tout); if ins(m) { tin = m } else { tout = m } } tin };
    let cut = |c: Vec<f64>| Cut { crv: crv.clone(), pts: c.into_iter().map(at).collect(), closed: false, sag };
    // the parameter pieces of the curve over [t0, t1] sampled n times; `closed`: [t0, t1] is a whole period
    let walk = |t0: f64, t1: f64, n: usize, closed: bool, is_line: bool| -> (Vec<Vec<f64>>, bool) {
        let ts: Vec<f64> = (0..=n).map(|i| t0 + (t1 - t0) * i as f64 / n as f64).collect();
        let flags: Vec<bool> = ts.iter().map(|&t| ins(t)).collect();
        // walk the samples once (a closed curve starting from an outside sample, wrapping around)
        let start = if closed { flags.iter().position(|f| !f).unwrap_or(0) } else { 0 };
        let idx = |k: usize| if closed { (start + k) % n } else { k };
        let par = |k: usize| if closed && start + k >= n { ts[(start + k) % n] + (t1 - t0) } else { ts[idx(k)] };
        let mut out = vec![];
        let mut cur: Option<Vec<f64>> = if !closed && flags[0] { Some(vec![ts[0]]) } else { None };
        for k in 0..n {
            let (fa, fb) = (flags[idx(k)], flags[idx(k + 1)]);
            let (ta, tb) = (par(k), par(k + 1));
            match (fa, fb) {
                (false, true) => cur = Some(vec![edge(tb, ta)]),
                (true, true) => if let Some(c) = cur.as_mut() { if !is_line { c.push(tb) } },
                (true, false) => if let Some(mut c) = cur.take() { c.push(edge(ta, tb)); out.push(c); },
                (false, false) => {}
            }
        }
        if let Some(mut c) = cur.take() { if is_line { c.push(*ts.last().unwrap()); } out.push(c); }
        (out.into_iter().filter(|c| c.len() >= 2).collect(), flags.iter().all(|&f| f))
    };
    match e {
        Exact::Line { o, d } => {
            let (l, h) = line_range(o, d, a, b);
            match [&da, &db].iter().map(|dm| dm.line_interval(&at, l, h)).collect::<Option<Vec<_>>>() {
                // both surfaces map the line affinely to (u, v): the inside part is one exact interval
                Some(iv) => { let (t0, t1) = iv.iter().fold((l, h), |(x, y), &(p, q)| (x.max(p), y.min(q))); if t1 > t0 { vec![cut(vec![t0, t1])] } else { vec![] } }
                None => walk(l, h, 64, false, true).0.into_iter().map(cut).collect(),
            }
        }
        Exact::Conic { x, y, ref brk, .. } => {
            let m = norm(x).max(norm(y));
            let h = 2.0 * (1.0 - sag / m).max(-1.0).dacos();
            let n = ((2.0 * PI / h).ceil() as usize).max(8);
            if brk.is_empty() {
                let (pieces, all_in) = walk(0.0, 2.0 * PI, n, true, false);
                // a closed curve entirely inside: one closed piece
                if pieces.is_empty() && all_in {
                    let mut pts: Vec<V> = (0..=n).map(|i| at(2.0 * PI * i as f64 / n as f64)).collect();
                    pts[n] = pts[0];
                    return vec![Cut { crv: crv.clone(), pts, closed: true, sag }];
                }
                pieces.into_iter().map(cut).collect()
            } else {
                // arcs between consecutive branch parameters
                let mut bs = brk.clone();
                bs.sort_by(f64::total_cmp);
                let first = bs[0];
                bs.push(first + 2.0 * PI);
                bs.windows(2).flat_map(|w| walk(w[0], w[1], ((n as f64 * (w[1] - w[0]) / (2.0 * PI)).ceil() as usize).max(4), false, false).0).map(cut).collect()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn moved(s: Box<dyn Surf>, x: V, y: V, z: V, t: V) -> Moved { Moved { s, r: frame(x, y, z), t } }
    /// every sampled point lies on both surfaces (exact implicit distances), chords are within the sampling's `sag`
    /// of the surfaces, and the exact curve lies on both surfaces between samples
    fn exact_on(a: &dyn Surf, b: &dyn Surf, cs: &[Cut]) {
        for c in cs {
            for p in &c.pts { for s in [a, b] { assert!(s.implicit(*p).unwrap() < 1e-12 * (1.0 + norm(*p)), "{p:?} off surface"); } }
            for w in c.pts.windows(2) { let m = mulv(addv(w[0], w[1]), 0.5); assert!(a.implicit(m).unwrap() <= 1.01 * c.sag + 1e-12 && b.implicit(m).unwrap() <= 1.01 * c.sag + 1e-12); }
            let (t0, t1) = (c.crv.param_of(c.pts[0]).unwrap(), c.crv.param_of(c.pts[c.pts.len() / 2]).unwrap());
            for k in 0..=8 { let t = t0 + (t1 - t0) * k as f64 / 8.0; let p = c.crv.ev(t).0; for s in [a, b] { assert!(s.implicit(p).unwrap() < 1e-12 * (1.0 + norm(p)), "{p:?} off surface"); } }
        }
    }
    #[test]
    fn coincident_surfaces_are_the_same_point_set() {
        let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let plane = |o: V, n: V| Analytic::Plane { o, n };
        assert!(coincident(plane([0.0, 0.0, 1.0], z), plane([5.0, 3.0, 1.0], mulv(z, -1.0)), 1e-7));
        assert!(!coincident(plane([0.0, 0.0, 1.0], z), plane([0.0, 0.0, 1.1], z), 1e-7));
        assert!(!coincident(plane([0.0; 3], z), plane([0.0; 3], x), 1e-7));
        let cyl = |o: V, axis: V, r: f64| Analytic::Cylinder { o, axis, r };
        assert!(coincident(cyl([0.0; 3], z, 2.0), cyl([0.0, 0.0, 7.0], mulv(z, -1.0), 2.0), 1e-7));
        assert!(!coincident(cyl([0.0; 3], z, 2.0), cyl([0.0; 3], z, 2.5), 1e-7));
        assert!(!coincident(cyl([0.0; 3], z, 2.0), cyl([0.0; 3], y, 2.0), 1e-7));
        let sph = |c: V, r: f64| Analytic::Sphere { c, r };
        assert!(coincident(sph(x, 1.0), sph(x, 1.0), 1e-7) && !coincident(sph(x, 1.0), sph(y, 1.0), 1e-7));
        let cone = |axis: V| Analytic::Cone { apex: [0.0; 3], axis, half_angle: 0.3 };
        assert!(coincident(cone(z), cone(z), 1e-7) && !coincident(cone(z), cone(mulv(z, -1.0)), 1e-7));
        assert!(!coincident(sph(x, 1.0), plane(x, z), 1e-7));
    }
    #[test]
    fn plane_cylinder_perpendicular_is_one_full_circle() {
        let cyl = moved(Box::new(Cyl { r: 4.0, h: 15.0, x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] }), [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]);
        let pl = Plane { o: [0.0, 0.0, 10.0], a: [1.0, 0.0, 0.0], b: [0.0, 1.0, 0.0], ext: 16.0 };
        let cs = intersect(&pl, &cyl).unwrap();
        assert_eq!(cs.len(), 1);
        assert!(cs[0].closed);
        exact_on(&pl, &cyl, &cs);
    }
    #[test]
    fn plane_cylinder_parallel_gives_two_clipped_lines() {
        let cyl = Cyl { r: 2.0, h: 5.0, x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] };
        let pl = Plane { o: [1.0, 0.0, 0.0], a: [0.0, 1.0, 0.0], b: [0.0, 0.0, 1.0], ext: 3.0 };
        let cs = intersect(&pl, &cyl).unwrap();
        assert_eq!(cs.len(), 2);
        for c in &cs { assert_eq!(c.pts.len(), 2); assert!((norm(sub(c.pts[1], c.pts[0])) - 6.0).abs() < 1e-9, "{:?}", c.pts); }
        exact_on(&pl, &cyl, &cs);
    }
    #[test]
    fn oblique_plane_cuts_an_ellipse_and_spheres_meet_in_a_circle() {
        let cyl = Cyl { r: 2.0, h: 50.0, x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] };
        let pl = Plane { o: [0.0; 3], a: [1.0, 0.0, 1.0], b: [0.0, 1.0, 0.0], ext: 10.0 };
        let cs = intersect(&pl, &cyl).unwrap();
        assert_eq!((cs.len(), cs[0].closed), (1, true));
        exact_on(&pl, &cyl, &cs);
        let (s1, s2) = (Sphere { r: 5.0 }, moved(Box::new(Sphere { r: 4.0 }), [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [3.0, 2.0, 1.0]));
        let cs = intersect(&s1, &s2).unwrap();
        assert_eq!(cs.len(), 1);
        exact_on(&s1, &s2, &cs);
    }
    #[test]
    fn torus_and_coaxial_cylinder_meet_in_two_circles() {
        let t = Torus { big: 10.0, r: 2.0 };
        let c = Cyl { r: 11.0, h: 5.0, x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] };
        let cs = intersect(&t, &c).unwrap();
        assert_eq!(cs.len(), 2);
        exact_on(&t, &c, &cs);
    }
    #[test]
    fn a_plane_touching_a_cylinder_meets_it_in_the_line_of_contact() {
        let cyl = Cyl { r: 2.0, h: 5.0, x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] };
        let touching = Plane { o: [2.0, 0.0, 0.0], a: [0.0, 1.0, 0.0], b: [0.0, 0.0, 1.0], ext: 3.0 };
        let cs = intersect(&touching, &cyl).unwrap();
        assert_eq!(cs.len(), 1);
        exact_on(&touching, &cyl, &cs);
    }
    #[test]
    fn singular_cases_go_to_the_tracer() {
        let cyl = Cyl { r: 2.0, h: 5.0, x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] };
        let cone = Cone { t: 1.0, v0: 0.0, v1: 5.0 };
        let through_apex = Plane { o: [0.0; 3], a: [1.0, 0.0, 0.0], b: [0.0, 1.0, 0.0], ext: 3.0 };
        assert!(intersect(&through_apex, &cone).is_none());
        // unequal crossing cylinders: not a closed-form case
        let c2 = moved(Box::new(Cyl { r: 1.5, h: 5.0, x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] }), [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0; 3]);
        assert!(intersect(&cyl, &c2).is_none());
    }
    #[test]
    fn parallel_cylinders_meet_in_two_lines() {
        let id = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let c1 = moved(Box::new(Cyl { r: 0.5, h: 1.0, x: id.0, y: id.1, z: id.2 }), id.0, id.1, id.2, [-0.3, 0.0, 0.0]);
        let c2 = moved(Box::new(Cyl { r: 0.5, h: 1.0, x: id.0, y: id.1, z: id.2 }), id.0, id.1, id.2, [0.3, 0.0, 0.0]);
        let cs = intersect(&c1, &c2).unwrap();
        assert_eq!(cs.len(), 2);
        exact_on(&c1, &c2, &cs);
    }
    #[test]
    fn equal_crossing_cylinders_give_four_arcs_between_two_branch_points() {
        let cyl = Cyl { r: 2.0, h: 5.0, x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] };
        let c2 = moved(Box::new(Cyl { r: 2.0, h: 5.0, x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] }), [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0; 3]);
        let cs = intersect(&cyl, &c2).unwrap();
        assert_eq!(cs.len(), 4);
        exact_on(&cyl, &c2, &cs);
        for c in &cs { for e in [c.pts[0], c.pts[c.pts.len() - 1]] { assert!(norm(sub(e, [0.0, 2.0, 0.0])) < 1e-9 || norm(sub(e, [0.0, -2.0, 0.0])) < 1e-9, "{e:?}"); } }
    }
}
