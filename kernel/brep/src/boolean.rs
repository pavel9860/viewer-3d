//! Boolean operations on bodies: union, intersection, difference.
//!
//! 1. All bodies (the first, then the tools) are merged into one working body (ids offset).
//! 2. Face pairs of different bodies whose boxes overlap (sweep over the sorted boxes), in parallel: SSI curves
//!    restricted to both faces, with exact points (edge curve ∩ other surface) where they cross or touch either
//!    face's edges. Closed-form curves (lines, conics) stay exact curves; only their sampling is coarse.
//!    Faces on one surface (coincident planes, same sphere, cylinder, cone, torus) have no intersection curves: each
//!    face's boundary edges, restricted to the other face, are the cuts (`imprint`).
//! 3. Vertices of different bodies at one point are one vertex; event points are welded; original edges are split at
//!    them (also where a piece runs along an edge, `along_events`); curve pieces become edges shared by the two
//!    faces (or are identified with an existing edge); edges on the same curve between the same vertices are one.
//! 4. Per face, in parallel: arrangement of its split boundary and its cuts in UV (half-edges) -> regions;
//!    each region is classified against every other body and kept by the operation: a region on another body's
//!    boundary (coincident faces) by the material on its two sides (`boundary_rule`), any other by its probe point.
//! 5. Kept regions become the faces of the result (the tools' reversed for a difference).
//!
//! The topology steps (events, arrangement, classification) work on polylines sampled at `TOPO_REL` of each
//! edge's extent: they decide sides, never distances, and every distance comes from the exact curves.
use crate::classify::{Side, Solid};
use crate::face_cache::FaceCache;
use crate::geom::*;
use crate::nurbs::{t_of, tess, Crv, PolyC};
use crate::par;
use crate::ssi::{intersect, solve_n, End, Kind, SAG as SSI_SAG};
use crate::ssi_analytic::Cut;
use crate::topo::*;
use crate::trim::{area, in_poly, seg_cross, seg_dist, topo_sag, Item, Trim, P2};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op { Union, Intersection, Difference }
/// provenance op id of the edges a boolean creates (intersection curves, `src` 0); every other entity of the result
/// keeps the origin of the input entity it comes from (a piece of a split edge is that edge, a region of a face is
/// that face), so `Origin` always names the operation that created the geometry
pub const OP_BOOLEAN: u32 = 1;

/// UV distance below which a curve segment counts as touching a boundary segment
const TOUCH: f64 = 1e-4;
/// residual accepted for an edge/surface point
const ACC: f64 = 1e-9;
/// UV distance for points on a face boundary, and for arrangement nodes of the same vertex
const UV_ON: f64 = 1e-9;
const NODE: f64 = 1e-6;

/// side tolerance of the classification (distance from a body's boundary within which a point is on it)
const CLASSIFY_TOL: f64 = 1e3 * ACC;

/// whether a region of body `own` that is `inside` (or outside) the other body `j` may be kept: outside every other
/// body, except inside all for an intersection, and inside the first for a tool's face of a difference
fn keeps(op: Op, own: usize, j: usize, inside: bool) -> bool {
    inside == match op { Op::Union => false, Op::Intersection => true, Op::Difference => own > 0 && j == 0 }
}

/// result material at a point, from the bodies that contain it: any (union), all (intersection), the first and no tool
fn material(op: Op, inside: &[bool]) -> bool {
    match op { Op::Union => inside.iter().any(|&x| x), Op::Intersection => inside.iter().all(|&x| x), Op::Difference => inside[0] && !inside[1..].iter().any(|&x| x) }
}

/// The boundary rule for a region on the boundary of other bodies. `minus` / `plus`: which bodies contain a point
/// just behind / in front of the region (its outward normal; its own body contains only the point behind). The
/// region lies on the result's boundary exactly where the material differs on its two sides; the face is reversed
/// when the material is in front of it. For a region on no other body's boundary it agrees with `keeps`.
fn boundary_rule(op: Op, minus: &[bool], plus: &[bool]) -> Option<bool> {
    let (m, p) = (material(op, minus), material(op, plus));
    (m != p).then_some(p)
}

#[derive(Default, Debug, Clone)]
pub struct Stats {
    pub pairs: usize,
    pub pieces: usize,
    pub cut_edges: usize,
    pub regions: usize,
    pub kept: usize,
    /// cut ends that meet nothing in the arrangement (must be 0)
    pub dangling: usize,
    /// regions on another body's boundary that the boundary rule cannot decide (a point just off the face is on a boundary too)
    pub on: usize,
}

#[derive(Clone)]
struct Ev { e: Id<Edge>, t: f64, p: V }
/// part of an intersection curve inside both faces; `ev[i]` = edges point i lies on. `crv` is the exact curve
/// the points lie on (closed-form intersections); traced curves have none: the polyline is the curve.
/// `tangent`: the surfaces touch along the piece (parallel normals): it separates no material, see `arrange`
struct Piece { f: [Id<Face>; 2], pts: Vec<V>, ev: Vec<Vec<Ev>>, closed: bool, crv: Option<Arc<dyn Crv>>, tangent: bool }
/// an intersection curve of two surfaces, before restriction to the faces
/// `own`: the boundary edge (and the index of its face in the pair) a coincident face's edge curve is, see `imprint`
struct Raw { pts: Vec<V>, closed: bool, crv: Option<Arc<dyn Crv>>, sag: f64, own: Option<(Id<Edge>, usize)> }

/// append `o` to `w`, returning the face id offset
fn append(w: &mut Body, o: &Body) -> u32 {
    let (nv, ne, nc, nl, nf) = (w.vertices.len() as u32, w.edges.len() as u32, w.coedges.len() as u32, w.loops.len() as u32, w.faces.len() as u32);
    for (_, v) in o.vertices.iter() { w.vertices.push(v.clone()); }
    for (_, e) in o.edges.iter() { let mut e = e.clone(); e.v = e.v.map(|v| Id::new((v.0 + nv) as usize)); w.edges.push(e); }
    for (_, c) in o.coedges.iter() { w.coedges.push(Coedge { edge: Id::new((c.edge.0 + ne) as usize), sense: c.sense }); }
    for (_, l) in o.loops.iter() { w.loops.push(Loop { coedges: l.coedges.iter().map(|c| Id::new((c.0 + nc) as usize)).collect() }); }
    for (_, f) in o.faces.iter() { let mut f = f.clone(); f.loops = f.loops.iter().map(|l| Id::new((l.0 + nl) as usize)).collect(); w.faces.push(f); }
    nf
}

/// where a line meets a plane, cylinder or sphere in closed form: the root nearest `t0` of the quadratic in the line
/// parameter (a touching line has a double root, -B / 2A, which a Newton solve finds only to the square root of its
/// tolerance). None for other curves or surfaces, a line parallel to the plane or along the cylinder, or no meeting.
fn line_surface(c: &dyn Crv, s: &dyn Surf, t0: f64) -> Option<(f64, f64)> {
    let crate::nurbs::Form::Line { o, d } = c.form()? else { return None };
    // a t^2 + b t + cc = rho^2 - r^2 along the line (rho: distance from the centre or axis); at the closest approach
    // rho - r within the tolerance is a touch
    let roots = |a: f64, b: f64, cc: f64, r: f64| -> Option<Vec<f64>> {
        if a <= 1e-24 * dot(d, d) { return None; }
        let tm = -b / (2.0 * a);
        let gap = cc - b * b / (4.0 * a);
        let off = gap / (r + (r * r + gap).max(0.0).sqrt()).max(1e-300);
        if off.abs() <= 1e-9 * r.max(1.0) { return Some(vec![tm]); }
        if off > 0.0 { return Some(vec![]); }
        let h = (-gap / a).sqrt();
        Some(vec![tm - h, tm + h])
    };
    let (ts, dist): (Vec<f64>, Box<dyn Fn(V) -> f64>) = match s.analytic()? {
        Analytic::Plane { o: q, n } => { let nd = dot(n, d); if nd.abs() <= 1e-12 * norm(d) { return None; } (vec![dot(n, sub(q, o)) / nd], Box::new(move |p: V| dot(n, sub(p, q)).abs())) }
        Analytic::Cylinder { o: q, axis, r } => {
            let (w, ax) = (sub(o, q), unit(axis));
            let (dp, wp) = (sub(d, mulv(ax, dot(d, ax))), sub(w, mulv(ax, dot(w, ax))));
            (roots(dot(dp, dp), 2.0 * dot(wp, dp), dot(wp, wp) - r * r, r)?, Box::new(move |p: V| { let v = sub(p, q); (norm(sub(v, mulv(ax, dot(v, ax)))) - r).abs() }))
        }
        Analytic::Sphere { c: q, r } => { let w = sub(o, q); (roots(dot(d, d), 2.0 * dot(w, d), dot(w, w) - r * r, r)?, Box::new(move |p: V| (norm(sub(p, q)) - r).abs())) }
        _ => return None,
    };
    let t = ts.into_iter().min_by(|x, y| (x - t0).abs().total_cmp(&(y - t0).abs()))?;
    Some((t, dist(c.point(t))))
}

/// where a circle meets a plane in closed form: the line where the two planes meet, against the circle (a touching
/// line gives the foot of the perpendicular from the centre). The parameter nearest `t0`; None for other pairs, a
/// circle parallel to the plane, or no meeting.
fn circle_plane(c: &dyn Crv, s: &dyn Surf, t0: f64) -> Option<(f64, f64)> {
    let crate::nurbs::Form::Conic { c: o, x, y, a, b } = c.form()? else { return None };
    if (a - b).abs() > 1e-12 * a || dot(x, y).abs() > 1e-12 { return None; }
    let Analytic::Plane { o: q, n } = s.analytic()? else { return None };
    // in the circle's frame: n.(o + u x + v y - q) = 0 is the line nx u + ny v = h
    let (nx, ny, h) = (dot(n, x), dot(n, y), dot(n, sub(q, o)));
    let l = nx.hypot(ny);
    if l <= 1e-12 { return None; }
    let dist = h / l; // signed distance of the line from the centre
    let foot = [nx * dist / l, ny * dist / l];
    let off = dist.abs() - a;
    let pts: Vec<[f64; 2]> = if off.abs() <= 1e-9 * a.max(1.0) { vec![foot] } else if off > 0.0 { return None } else {
        let k = (a * a - dist * dist).sqrt();
        let along = [-ny / l, nx / l];
        vec![[foot[0] + along[0] * k, foot[1] + along[1] * k], [foot[0] - along[0] * k, foot[1] - along[1] * k]]
    };
    let ts = pts.iter().map(|p| p[1].atan2(p[0]));
    // the parameter of each point moved by whole periods next to t0
    let t = ts.map(|t| t + (2.0 * PI) * ((t0 - t) / (2.0 * PI)).round()).min_by(|u, v| (u - t0).abs().total_cmp(&(v - t0).abs()))?;
    Some((t, dot(n, sub(c.point(t), q)).abs()))
}

/// point where curve c meets surface s, from a guess (damped Gauss-Newton on c(t) - s(u, v)): (t, residual)
fn curve_surface(c: &dyn Crv, s: &dyn Surf, t0: f64, p0: V) -> (f64, f64) {
    if let Some(r) = line_surface(c, s, t0).or_else(|| circle_plane(c, s, t0)) { return r; }
    let (t, res) = curve_surface_solve(c, s, t0, p0);
    (touch_refine(c, s, t, res).unwrap_or(t), res)
}

/// where a curve touches a surface (its tangent in the surface's tangent plane) the distance has a double root and the
/// solve above finds the point only to the square root of its residual; the touching point is the simple root of the
/// tangency condition c'(t) . n(c(t)) = 0 (secant steps), kept when it still lies on the surface
fn touch_refine(c: &dyn Crv, s: &dyn Surf, t: f64, res: f64) -> Option<f64> {
    let g = |x: f64| { let (p, d, _) = c.ev(x); let [u, v] = s.uv_of(p); let e = s.ev(u, v); dot(unit(d), unit(cross(e.u, e.v))) };
    if g(t).abs() > 1e-3 { return None; } // a crossing: well conditioned already
    let h = 1e-5 * (1.0 + t.abs());
    let (mut a, mut b) = (t - h, t + h);
    let (mut ga, mut gb) = (g(a), g(b));
    for _ in 0..40 {
        if gb == ga { break; }
        let x = b - gb * (b - a) / (gb - ga);
        a = b; ga = gb; b = x; gb = g(b);
        if (b - a).abs() <= 4.0 * f64::EPSILON * (1.0 + b.abs()) { break; }
    }
    // a touching point a little away from the solve's answer, still on the surface within the solve's accuracy
    ((b - t).abs() <= 1e3 * h && dist(s, c.point(b)) <= res.max(ACC)).then_some(b)
}

fn curve_surface_solve(c: &dyn Crv, s: &dyn Surf, t0: f64, p0: V) -> (f64, f64) {
    let uv = s.uv_of(p0);
    let mut x = [t0, uv[0], uv[1]];
    let res = |x: &[f64; 3]| sub(c.ev(x[0]).0, s.ev(x[1], x[2]).p);
    let mut r = res(&x);
    let mut lam = 1e-12;
    for _ in 0..80 {
        let f = dot(r, r);
        if f < 1e-30 { break; }
        let (d1, e) = (c.ev(x[0]).1, s.ev(x[1], x[2]));
        let j = [d1, mulv(e.u, -1.0), mulv(e.v, -1.0)];
        let mut a = [[0.0; 3]; 3];
        for p in 0..3 { for q in 0..3 { a[p][q] = dot(j[p], j[q]); } }
        let g = [0, 1, 2].map(|p| -dot(j[p], r));
        let tr = (a[0][0] + a[1][1] + a[2][2]).max(1e-300);
        let mut ok = false;
        for _ in 0..12 {
            let mut ad = a;
            for k in 0..3 { ad[k][k] += lam * tr; }
            if let Some(dx) = solve_n(ad, g) {
                let xn = [x[0] + dx[0], x[1] + dx[1], x[2] + dx[2]];
                let rn = res(&xn);
                if dot(rn, rn) < f { x = xn; r = rn; lam = (lam * 0.1).max(1e-15); ok = true; break; }
            }
            lam *= 10.0;
        }
        if !ok { break; }
    }
    (x[0], norm(r))
}

/// point where curves a and b meet, from guesses (damped Gauss-Newton on a(s) - b(t)): (s, t, residual)
fn curve_curve(a: &dyn Crv, b: &dyn Crv, s0: f64, t0: f64) -> (f64, f64, f64) {
    let mut x = [s0, t0];
    let res = |x: &[f64; 2]| sub(a.ev(x[0]).0, b.ev(x[1]).0);
    let mut r = res(&x);
    let mut lam = 1e-12;
    for _ in 0..80 {
        let f = dot(r, r);
        if f < 1e-30 { break; }
        let j = [a.ev(x[0]).1, mulv(b.ev(x[1]).1, -1.0)];
        let n = [[dot(j[0], j[0]), dot(j[0], j[1])], [dot(j[1], j[0]), dot(j[1], j[1])]];
        let g = [-dot(j[0], r), -dot(j[1], r)];
        let tr = (n[0][0] + n[1][1]).max(1e-300);
        let mut ok = false;
        for _ in 0..12 {
            let m = [[n[0][0] + lam * tr, n[0][1]], [n[1][0], n[1][1] + lam * tr]];
            let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
            if det.abs() > 1e-300 {
                let dx = [(g[0] * m[1][1] - m[0][1] * g[1]) / det, (m[0][0] * g[1] - g[0] * m[1][0]) / det];
                let xn = [x[0] + dx[0], x[1] + dx[1]];
                let rn = res(&xn);
                if dot(rn, rn) < f { x = xn; r = rn; lam = (lam * 0.1).max(1e-15); ok = true; break; }
            }
            lam *= 10.0;
        }
        if !ok { break; }
    }
    // touching curves: the solve above is ill-conditioned along the common tangent (error ~ the square root of the
    // residual); for a line or circle touching a circle in its plane the touching point has a closed form
    if let Some(p) = touch_point(a, b, a.point(x[0])) {
        if let (Some(s), Some(t)) = (a.param_of(p), b.param_of(p)) {
            let rn = sub(a.point(s), b.point(t));
            if dot(rn, rn) <= dot(r, r).max(1e-24) { return (s, t, norm(rn)); }
        }
    }
    (x[0], x[1], norm(r))
}

/// the point where a line or circle touches a circle in the same plane, near `p` (None for any other pair, or curves
/// that cross there)
fn touch_point(a: &dyn Crv, b: &dyn Crv, p: V) -> Option<V> {
    use crate::nurbs::Form;
    let circle = |f: Form| match f { Form::Conic { c, x, y, a, b } if (a - b).abs() <= 1e-12 * a && dot(x, y).abs() < 1e-12 => Some((c, unit(cross(x, y)), a)), _ => None };
    let (fa, fb) = (a.form()?, b.form()?);
    let (fa, fb) = if circle(fa).is_none() { (fb, fa) } else { (fa, fb) };
    let (c, n, r) = circle(fa)?;
    let q = match fb {
        // a line in the circle's plane: the foot of the perpendicular from the centre
        Form::Line { o, d } => {
            if dot(d, n).abs() > 1e-9 * norm(d) || dot(sub(o, c), n).abs() > 1e-9 * r { return None; }
            let u = unit(d);
            addv(o, mulv(u, dot(sub(c, o), u)))
        }
        // two coplanar circles: on the line of centres, at distance r from c
        f => {
            let (c2, n2, _) = circle(f)?;
            if norm(cross(n, n2)) > 1e-9 || dot(sub(c2, c), n).abs() > 1e-9 * r { return None; }
            let u = unit(sub(c2, c));
            let (q1, q2) = (addv(c, mulv(u, r)), sub(c, mulv(u, r)));
            if norm(sub(q1, p)) < norm(sub(q2, p)) { q1 } else { q2 }
        }
    };
    // touching: the point is on the circle (both curves pass through it with one tangent) and near the solve's answer
    ((norm(sub(q, c)) - r).abs() <= 1e-9 * r && norm(sub(q, p)) <= 1e-4 * r.max(1.0)).then_some(q)
}

/// the point at half the length of a polyline
fn half_way(p: &[V]) -> V {
    let len: f64 = p.windows(2).map(|q| norm(sub(q[1], q[0]))).sum();
    let mut left = 0.5 * len;
    for q in p.windows(2) {
        let l = norm(sub(q[1], q[0]));
        if l >= left && l > 0.0 { return addv(q[0], mulv(sub(q[1], q[0]), left / l)); }
        left -= l;
    }
    p[p.len() / 2]
}

/// t moved by whole periods into the edge's range (within a relative slack), if possible
fn on_edge(e: &Edge, c: &dyn Crv, t: f64) -> Option<f64> {
    let span = e.t[1] - e.t[0];
    let ks: &[f64] = if c.periodic() { &[0.0, 1.0, -1.0, 2.0, -2.0] } else { &[0.0] };
    ks.iter().map(|k| t + k * 2.0 * PI).find(|t| { let l = (t - e.t[0]) / span; (-1e-7..=1.0 + 1e-7).contains(&l) })
}

/// distance between the 3D segments ab and cd
fn seg_dist3(a: V, b: V, c: V, d: V) -> f64 {
    let (u, v, w) = (sub(b, a), sub(d, c), sub(a, c));
    let (uu, uv, vv, uw, vw) = (dot(u, u), dot(u, v), dot(v, v), dot(u, w), dot(v, w));
    let den = uu * vv - uv * uv;
    let mut s = if den > 1e-30 * uu * vv { ((uv * vw - vv * uw) / den).clamp(0.0, 1.0) } else { 0.0 };
    let mut t = if vv > 0.0 { ((vw + s * uv) / vv).clamp(0.0, 1.0) } else { 0.0 };
    s = if uu > 0.0 { ((t * uv - uw) / uu).clamp(0.0, 1.0) } else { 0.0 };
    t = if vv > 0.0 { ((vw + s * uv) / vv).clamp(0.0, 1.0) } else { 0.0 };
    norm(sub(addv(a, mulv(u, s)), addv(c, mulv(v, t))))
}

/// exact points where the polyline `pts` (on the face's surface and on `other`) crosses or touches the face's edges
/// event points within `weld` of a polyline point are that point. `own`: the polyline is the boundary edge `own` of a
/// face on the same surface as this one (`other` is that surface): its meetings with this face's edges are those of
/// the two curves, and both edges get the event (an edge running along `own` has no isolated meeting)
fn boundary_events(w: &Body, tr: &Trim, s: &dyn Surf, other: &dyn Surf, weld: f64, sag: f64, own: Option<Id<Edge>>, pts: &mut Vec<V>, ev: &mut Vec<Vec<Ev>>) {
    // a chord is within the samplings' tolerances of its curve, so a touch may show as a gap of that size in UV
    let touch = TOUCH + 2.0 * (tr.sag + sag) * tr.uv_scale;
    let uvs: Vec<P2> = pts.iter().map(|&p| tr.uv(s, p)).collect();
    let segs: Vec<(P2, P2)> = (0..pts.len() - 1).map(|j| (uvs[j], tr.unwrap(Some(uvs[j]), uvs[j + 1]))).collect();
    // per sheet, the boundary segments near the whole polyline: the only ones any of its chords can meet
    let shifts = tr.shifts();
    let cands: Vec<Vec<(&Item, usize)>> = shifts.iter().map(|sh| {
        let mut bb = [f64::MAX, f64::MIN, f64::MAX, f64::MIN];
        for &(a, b) in &segs { for q in [a, b] { bb = [bb[0].min(q[0] + sh[0] - touch), bb[1].max(q[0] + sh[0] + touch), bb[2].min(q[1] + sh[1] - touch), bb[3].max(q[1] + sh[1] + touch)]; } }
        let mut v = vec![];
        if !(bb[1] < tr.bb[0] || bb[0] > tr.bb[1] || bb[3] < tr.bb[2] || bb[2] > tr.bb[3]) { tr.each_segment_near(bb, |it, j| v.push((it, j))); }
        v.sort_unstable_by_key(|&(it, j)| (it as *const Item as usize, j));
        v.dedup_by_key(|&mut (it, j)| (it as *const Item as usize, j));
        v
    }).collect();
    if cands.iter().all(|c| c.is_empty()) { return; }
    let (mut k, mut jj) = (0, 0);
    while jj < segs.len() {
        let (p0, p1) = (pts[k], pts[k + 1]);
        let (a, b) = segs[jj];
        jj += 1;
        let mut hits: Vec<(f64, Ev)> = vec![];
        for (sh, cand) in shifts.iter().zip(&cands) {
            let (a, b) = ([a[0] + sh[0], a[1] + sh[1]], [b[0] + sh[0], b[1] + sh[1]]);
            let bb = [a[0].min(b[0]) - touch, a[0].max(b[0]) + touch, a[1].min(b[1]) - touch, a[1].max(b[1]) + touch];
            {
                for &(it, j) in cand {
                    let ed = w.edges.get(it.e);
                    let Some(c) = ed.curve.as_deref() else { continue };
                    let (c0, c1) = (it.uv[j], it.uv[j + 1]);
                    if c0[0].max(c1[0]) < bb[0] || c0[0].min(c1[0]) > bb[1] || c0[1].max(c1[1]) < bb[2] || c0[1].min(c1[1]) > bb[3] { continue; }
                    let (sa, sb, crossing) = match seg_cross(a, b, c0, c1) {
                        Some((x, y)) => (x, y, true),
                        None if seg_dist(a, b, c0, c1) <= touch => (0.5, 0.5, false),
                        None => continue,
                    };
                    let g = addv(p0, mulv(sub(p1, p0), sa));
                    // the chords of both polylines are within their tolerances of the curves: chords that meet (or touch)
                    // farther apart in space than that are no event
                    let apart = if crossing { norm(sub(g, addv(it.p[j], mulv(sub(it.p[j + 1], it.p[j]), sb)))) } else { seg_dist3(p0, p1, it.p[j], it.p[j + 1]) };
                    if apart > 3.0 * (tr.sag + sag) + weld { continue; }
                    let tg = it.t[j] + (it.t[j + 1] - it.t[j]) * sb;
                    let oc = own.and_then(|o| w.edges.get(o).curve.as_deref());
                    let (t, res, t_own) = match oc {
                        Some(o) => { let (s1, t, res) = curve_curve(o, c, t_of(o, g), tg); (t, res, Some(s1)) }
                        None => { let (t, res) = curve_surface(c, other, tg, g); (t, res, None) }
                    };
                    if !(res <= ACC) { continue; }
                    let Some(t) = on_edge(ed, c, t) else { continue };
                    // an edge running on the other surface overlaps it: no isolated point (its ends come from other edges)
                    let h = 1e-3 * (ed.t[1] - ed.t[0]);
                    let runs_on = |x: f64| match oc { Some(o) => { let q = c.ev(x).0; norm(sub(o.point(t_of(o, q)), q)) <= weld } None => dist(other, c.ev(x).0) <= ACC };
                    if [t - h, t + h].iter().all(|&x| runs_on(x)) { continue; }
                    let q = c.ev(t).0;
                    // the point must also lie on the own edge's range
                    let own_ev = match (own, t_own) { (Some(o), Some(t1)) => match on_edge(w.edges.get(o), oc.unwrap(), t1) { Some(t1) => Some(Ev { e: o, t: t1, p: q }), None => continue }, _ => None };
                    let ab = sub(p1, p0);
                    // a point beyond this segment's ends belongs to the neighbouring segment (which finds it too)
                    let raw = dot(sub(q, p0), ab) / dot(ab, ab);
                    let slack = weld / norm(ab).max(1e-300);
                    // (NaN-safe: a zero-length segment, a repeated polyline point, has no point of its own)
                    if !(raw >= -slack && raw <= 1.0 + slack) { continue; }
                    let along = raw.clamp(0.0, 1.0);
                    if norm(sub(q, addv(p0, mulv(ab, along)))) > 10.0 * sag.max(SSI_SAG) { continue; }
                    if !hits.iter().any(|h| h.1.e == it.e && norm(sub(h.1.p, q)) < weld) {
                        hits.push((along, Ev { e: it.e, t, p: q }));
                        if let Some(o) = own_ev { hits.push((along, o)); }
                    }
                }
            }
        }
        hits.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut ins: Vec<(V, Vec<Ev>)> = vec![];
        for (_, h) in hits {
            let at = if norm(sub(h.p, p0)) < weld { Some(k) } else if norm(sub(h.p, p1)) < weld { Some(k + 1) } else { None };
            match at {
                Some(i) => if !ev[i].iter().any(|x| x.e == h.e) { ev[i].push(h); },
                None => match ins.iter_mut().find(|x| norm(sub(x.0, h.p)) < weld) { Some(x) => x.1.push(h), None => ins.push((h.p, vec![h])) },
            }
        }
        let n = ins.len();
        for (j, (p, e)) in ins.into_iter().enumerate() { pts.insert(k + 1 + j, p); ev.insert(k + 1 + j, e); }
        k += 1 + n;
    }
}

/// SSI of two faces restricted to both, with boundary events
fn pair_pieces(w: &Body, trims: &[Trim], weld: f64, fa: Id<Face>, fb: Id<Face>) -> Vec<Piece> {
    let (sa, sb) = (w.faces.get(fa).surface.as_ref(), w.faces.get(fb).surface.as_ref());
    if sa.analytic().zip(sb.analytic()).map_or(false, |(a, b)| crate::ssi_analytic::coincident(a, b, weld)) { return imprint(w, trims, weld, fa, fb); }
    // only the parts under the faces matter: intersect the surfaces over the faces' parameter boxes
    let (wa, wb) = (window(sa, &trims[fa.ix()]), window(sb, &trims[fb.ix()]));
    let t0 = std::time::Instant::now();
    let curves: Vec<Raw> = match crate::ssi_analytic::intersect(&wa, &wb) {
        Some(cs) => cs.into_iter().map(|Cut { crv, pts, closed, sag }| Raw { pts, closed, crv: Some(crv), sag, own: None }).collect(),
        None => intersect(&wa, &wb).0.into_iter().filter(|c| c.kind != Kind::Isolated).map(|c| Raw { closed: c.ends.0 == End::Closed && norm(sub(c.pts[0], c.pts[c.pts.len() - 1])) < 1e-12, pts: c.pts, crv: None, sag: SSI_SAG, own: None }).collect(),
    };
    if crate::debug("time") && t0.elapsed().as_secs_f64() > 0.5 { eprintln!("  ssi {:.1} s, {} curves", t0.elapsed().as_secs_f64(), curves.len()); }
    restrict(w, trims, weld, fa, fb, curves)
}

/// Faces on one surface have no intersection curves: each face's boundary edges, restricted to the other face, are
/// the cuts. A piece is a part of an edge inside the other face (or along its boundary); it is cut where it crosses
/// the other face's edges (`boundary_events` in `own` mode) and where edges along it end (`along_events`), so the
/// arrangement of each face gets its cuts as the edges of the other.
fn imprint(w: &Body, trims: &[Trim], weld: f64, fa: Id<Face>, fb: Id<Face>) -> Vec<Piece> {
    let mut curves = vec![];
    for (k, f) in [fa, fb].into_iter().enumerate() {
        let tr = &trims[f.ix()];
        let mut seen: Vec<Id<Edge>> = vec![];
        for it in tr.loops.iter().flatten() {
            if seen.contains(&it.e) { continue; }
            seen.push(it.e);
            let ed = w.edges.get(it.e);
            let mut pts = it.p.clone();
            if !it.sense { pts.reverse(); }
            if ed.curve.is_none() || pts.len() < 2 { continue; }
            let closed = norm(sub(pts[0], pts[pts.len() - 1])) < weld;
            curves.push(Raw { pts, closed, crv: ed.curve.clone(), sag: tr.sag, own: Some((it.e, k)) });
        }
    }
    restrict(w, trims, weld, fa, fb, curves)
}

/// intersection curves of two faces' surfaces restricted to both faces, with boundary events
fn restrict(w: &Body, trims: &[Trim], weld: f64, fa: Id<Face>, fb: Id<Face>, curves: Vec<Raw>) -> Vec<Piece> {
    let (sa, sb) = (w.faces.get(fa).surface.as_ref(), w.faces.get(fb).surface.as_ref());
    let mut out = vec![];
    let normal = |sf: &dyn Surf, p: V| { let [u, v] = sf.uv_of(p); let d = sf.ev(u, v); unit(cross(d.u, d.v)) };
    for c in curves {
        if c.pts.len() < 2 { continue; }
        // surfaces that touch along the curve (normals parallel at its middle and quarter points); a coincident face's
        // edge (`own`) is not a contact: it bounds the shared region
        let touching = |p: &[V]| c.own.is_none() && [p.len() / 4, p.len() / 2, 3 * p.len() / 4].iter().all(|&i| norm(cross(normal(sa, p[i]), normal(sb, p[i]))) < 1e-6);
        let mut pts = c.pts;
        let mut ev = vec![vec![]; pts.len()];
        for (k, (f, s, other)) in [(fa, sa, sb), (fb, sb, sa)].into_iter().enumerate() {
            if c.own.map_or(false, |o| o.1 == k) { continue; }
            boundary_events(w, &trims[f.ix()], s, other, weld, c.sag, c.own.map(|o| o.0), &mut pts, &mut ev);
        }
        let along = c.crv.as_deref().map(|k| along_events(w, trims, weld, c.sag, [fa, fb], k, &mut pts, &mut ev)).unwrap_or_default();
        // a point of the curve is in a face when it is inside its sampled boundary or on a boundary edge along the curve
        // (the sampled boundary and the sampled curve differ by their chordal tolerances there)
        let inside = |p: V| [(fa, sa), (fb, sb)].iter().enumerate().all(|(k, &(f, s))| {
            let t = &trims[f.ix()];
            // the chord's point moved onto the curve
            let q = c.crv.as_deref().map_or(p, |x| x.point(t_of(x, p)));
            t.covers(t.uv(s, p), UV_ON) || along[k].iter().any(|&e| { let ed = w.edges.get(e); let c = ed.curve.as_deref().unwrap(); let t = t_of(c, q); on_edge(ed, c, t).is_some() && norm(sub(c.point(t), q)) <= weld })
        });
        // an exact curve changes sides only at its events (every crossing of a boundary is one): one test per run between
        // events. A traced polyline is tested per segment.
        let at = |k: usize| inside(mulv(addv(pts[k], pts[k + 1]), 0.5));
        let mut seg_in: Vec<bool> = if c.crv.is_some() {
            let mut v = vec![false; pts.len() - 1];
            let mut a = 0;
            while a < v.len() {
                let mut b = a + 1;
                while b < v.len() && ev[b].is_empty() { b += 1; }
                let side = at((a + b) / 2);
                v[a..b].iter_mut().for_each(|x| *x = side);
                a = b;
            }
            v
        } else { (0..pts.len() - 1).map(at).collect() };
        let closed = c.closed;
        if closed {
            // cyclic: start at an outside segment, else at an event, else keep as a closed piece
            let n = pts.len() - 1;
            let start = seg_in.iter().position(|x| !x).or_else(|| (0..n).find(|&i| !ev[i].is_empty()));
            match start {
                Some(s) if s > 0 => {
                    let mut e0 = std::mem::take(&mut ev[0]);
                    e0.extend(ev[n].drain(..));
                    ev[0] = e0;
                    pts.pop(); ev.pop();
                    pts.rotate_left(s); ev.rotate_left(s); seg_in.rotate_left(s);
                    pts.push(pts[0]); ev.push(ev[0].clone());
                }
                Some(_) => {}
                None => { let tangent = touching(&pts); out.push(Piece { f: [fa, fb], pts, ev, closed: true, crv: c.crv.clone(), tangent }); continue; }
            }
        }
        let mut k = 0;
        while k < seg_in.len() {
            if !seg_in[k] { k += 1; continue; }
            let k0 = k;
            while k < seg_in.len() && seg_in[k] { k += 1; }
            // a run end without an event, within the weld tolerance (along the curve) of an event: the tail past the
            // boundary is below model resolution; the run ends at the event
            let (mut i0, mut i1) = (k0, k);
            let arc = |a: usize, b: usize| pts[a..=b].windows(2).map(|q| norm(sub(q[1], q[0]))).sum::<f64>();
            if ev[i0].is_empty() { if let Some(j) = (i0 + 1..i1).find(|&j| !ev[j].is_empty()) { if arc(i0, j) <= weld { i0 = j; } } }
            if ev[i1].is_empty() { if let Some(j) = (i0 + 1..i1).rev().find(|&j| !ev[j].is_empty()) { if arc(j, i1) <= weld { i1 = j; } } }
            out.push(Piece { f: [fa, fb], pts: pts[i0..=i1].to_vec(), ev: ev[i0..=i1].to_vec(), closed: false, crv: c.crv.clone(), tangent: touching(&pts[i0..=i1]) });
        }
    }
    out
}

/// Boundary edges of the faces that run along the exact curve `crv` of a piece (an edge the intersection curve
/// coincides with, or a face's own edge in an imprint) make their end vertices vertices of the piece, and every event
/// of the piece that lies on such an edge splits it too: the piece and the edges along it are then cut at the same
/// points, so that the pieces between them are identified with the edges. Returns those edges per face.
fn along_events(w: &Body, trims: &[Trim], weld: f64, sag: f64, faces: [Id<Face>; 2], crv: &dyn Crv, pts: &mut Vec<V>, ev: &mut Vec<Vec<Ev>>) -> [Vec<Id<Edge>>; 2] {
    let on_crv = |q: V| norm(sub(crv.point(t_of(crv, q)), q)) <= weld;
    let mut edges: Vec<(Id<Edge>, [V; 2])> = vec![];
    let mut of_face: [Vec<Id<Edge>>; 2] = Default::default();
    for (k, f) in faces.iter().enumerate() {
        for it in trims[f.ix()].loops.iter().flatten() {
            let n = it.p.len();
            // along the whole edge: every sample and the edge's own point between consecutive samples (an edge that only
            // touches the curve at some samples fails between them)
            let mid = |i: usize| w.edges.get(it.e).curve.as_deref().map(|c| c.point(0.5 * (it.t[i] + it.t[i + 1])));
            if !of_face[k].contains(&it.e) && it.p.iter().all(|&q| on_crv(q)) && (0..n - 1).all(|i| mid(i).map_or(true, |q| on_crv(q))) {
                of_face[k].push(it.e);
                if !edges.iter().any(|x| x.0 == it.e) { edges.push((it.e, [it.p[0], it.p[n - 1]])); }
            }
        }
    }
    if edges.is_empty() { return of_face; }
    // candidate points: the piece's events and the ends of the edges along it
    let mut cand: Vec<V> = (0..pts.len()).filter(|&i| !ev[i].is_empty()).map(|i| pts[i]).collect();
    cand.extend(edges.iter().flat_map(|x| x.1));
    let closed = norm(sub(pts[0], pts[pts.len() - 1])) < weld;
    for q in cand {
        // the polyline point or chord the point belongs to (none: it is not on this part of the curve)
        let mut at = (0..pts.len()).find(|&k| norm(sub(pts[k], q)) < weld).map(|k| (k, false));
        if at.is_none() {
            at = (0..pts.len() - 1).filter_map(|k| {
                let ab = sub(pts[k + 1], pts[k]);
                let raw = dot(sub(q, pts[k]), ab) / dot(ab, ab).max(1e-300);
                let d = norm(sub(q, addv(pts[k], mulv(ab, raw.clamp(0.0, 1.0)))));
                (raw > 0.0 && raw < 1.0 && d <= 10.0 * sag.max(SSI_SAG) && on_crv(q)).then_some((d, k))
            }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|b| (b.1, true));
        }
        let Some((k, split)) = at else { continue };
        let evs: Vec<Ev> = edges.iter().filter_map(|&(e, _)| {
            let (ed, c) = (w.edges.get(e), w.edges.get(e).curve.as_deref()?);
            let t = t_of(c, q);
            (norm(sub(c.point(t), q)) <= weld).then_some(())?;
            on_edge(ed, c, t).map(|t| Ev { e, t, p: q })
        }).collect();
        let i = if split { pts.insert(k + 1, q); ev.insert(k + 1, vec![]); k + 1 } else { k };
        for x in evs { if !ev[i].iter().any(|y| y.e == x.e) { ev[i].push(x); } }
    }
    // a closed curve's first and last points are one
    if closed {
        let (n, first) = (pts.len() - 1, ev[0].clone());
        let last = std::mem::take(&mut ev[n]);
        for x in last.into_iter().chain(first) { if !ev[0].iter().any(|y| y.e == x.e) { ev[0].push(x); } }
        ev[n] = ev[0].clone();
    }
    of_face
}

/// the surface over the face's parameter box (raw parameters), padded by 2%
fn window<'a>(s: &'a dyn Surf, tr: &Trim) -> Window<'a> {
    let (u0, u1) = { let a = tr.raw([tr.bb[0], 0.0])[0]; let b = tr.raw([tr.bb[1], 0.0])[0]; (a.min(b), a.max(b)) };
    let (pu, pv) = (0.02 * (u1 - u0) + 1e-9, 0.02 * (tr.bb[3] - tr.bb[2]) + 1e-9);
    Window::new(s, [u0 - pu, u1 + pu, tr.bb[2] - pv, tr.bb[3] + pv])
}

/// vertices welded within a distance (uniform grid)
struct Weld { tol: f64, grid: HashMap<[i64; 3], Vec<Id<Vertex>>> }
impl Weld {
    fn key(&self, p: V) -> [i64; 3] { p.map(|x| (x / (4.0 * self.tol)).floor() as i64) }
    fn add(&mut self, id: Id<Vertex>, p: V) { let k = self.key(p); self.grid.entry(k).or_default().push(id); }
    fn get(&mut self, w: &mut Body, p: V) -> Id<Vertex> {
        let k = self.key(p);
        let mut best: Option<(f64, Id<Vertex>)> = None;
        for dx in -1..=1 { for dy in -1..=1 { for dz in -1..=1 {
            for &v in self.grid.get(&[k[0] + dx, k[1] + dy, k[2] + dz]).into_iter().flatten() {
                let d = norm(sub(w.vertices.get(v).p, p));
                if d <= self.tol && best.map_or(true, |b| d < b.0) { best = Some((d, v)); }
            }
        } } }
        if let Some((d, v)) = best { let vt = &mut w.vertices.get_mut(v).tol; *vt = vt.max(d); return v; }
        let v = w.vertices.push(Vertex { p, tol: w.tol });
        self.add(v, p);
        v
    }
}

/// a region of a face: loops of (edge, coedge sense), outer first
/// marks a pole-line connector in an arrangement: part of the parameter-space boundary, not an edge
fn no_edge() -> Id<Edge> { Id::new(u32::MAX as usize) }
struct Region { loops: Vec<Vec<(Id<Edge>, bool)>>, probe: P2 }

/// arrangement of a face's split boundary and cuts in UV: regions inside the face, and the dangling count. A cut
/// where the surfaces only touch (`tangent`) separates no material: where it ends inside the face (a dangling end,
/// repeatedly) it is left out; every other dangling end is a failure the caller reports.
fn arrange(w: &Body, s: &dyn Surf, tr: &Trim, cuts: &[Id<Edge>], cut_pts: &HashMap<Id<Edge>, Vec<V>>, tangent: &std::collections::HashSet<Id<Edge>>) -> (Vec<Region>, usize) {
    // items: (edge, polyline along the edge use, use sense, end vertices)
    let mut items: Vec<(Id<Edge>, Vec<P2>, bool, [Id<Vertex>; 2])> = tr.loops.iter().flatten().map(|it| (it.e, it.uv.clone(), it.sense, it.v)).collect();
    // a loop that passes a pole jumps along the pole line (one vertex, two parameters): a connector with no edge
    for l in &tr.loops {
        for (i, it) in l.iter().enumerate() {
            let nx = &l[(i + 1) % l.len()];
            let (a, b) = (it.uv[it.uv.len() - 1], nx.uv[0]);
            if a != b { items.push((no_edge(), vec![a, b], true, [it.v[1], nx.v[0]])); }
        }
    }
    let nbi = items.len();
    for &e in cuts {
        let ed = w.edges.get(e);
        let p: Vec<V> = match cut_pts.get(&e) {
            Some(p) => p.clone(),
            None => {
                let c = ed.curve.as_deref().unwrap();
                let mut p: Vec<V> = tess(c, ed.t[0], ed.t[1], topo_sag(c, ed.t[0], ed.t[1])).into_iter().map(|t| c.point(t)).collect();
                let n = p.len();
                p[0] = w.vertices.get(ed.v[0]).p;
                p[n - 1] = w.vertices.get(ed.v[1]).p;
                p
            }
        };
        items.push((e, tr.polyline(s, &p), true, ed.v));
    }
    let mut nodes: Vec<(Id<Vertex>, P2)> = vec![];
    let mut of_vertex: HashMap<Id<Vertex>, Vec<usize>> = HashMap::new();
    let mut node = |v: Id<Vertex>, q: P2| -> usize {
        let at = of_vertex.entry(v).or_default();
        if let Some(&i) = at.iter().find(|&&i| (nodes[i].1[0] - q[0]).hypot(nodes[i].1[1] - q[1]) < NODE) { return i; }
        nodes.push((v, q));
        at.push(nodes.len() - 1);
        nodes.len() - 1
    };
    let ends: Vec<[usize; 2]> = items.iter().map(|it| [node(it.3[0], it.1[0]), node(it.3[1], it.1[it.1.len() - 1])]).collect();
    let mut alive = vec![true; items.len()];
    loop {
        let mut deg = vec![0usize; nodes.len()];
        for (i, e) in ends.iter().enumerate() { if alive[i] { deg[e[0]] += 1; deg[e[1]] += 1; } }
        let drop: Vec<usize> = (nbi..items.len()).filter(|&i| alive[i] && tangent.contains(&items[i].0) && (deg[ends[i][0]] == 1 || deg[ends[i][1]] == 1)).collect();
        if drop.is_empty() { break; }
        for i in drop { alive[i] = false; }
    }
    // half-edge h: item h/2, forward when even; region on the left
    let nh = 2 * items.len();
    let from = |h: usize| ends[h / 2][h % 2];
    let to = |h: usize| ends[h / 2][1 - h % 2];
    let path = |h: usize| -> Vec<P2> { let p = &items[h / 2].1; if h % 2 == 0 { p.clone() } else { p.iter().rev().copied().collect() } };
    let angle = |h: usize| {
        let p = &items[h / 2].1;
        let at = |i: usize| if h % 2 == 0 { p[i] } else { p[p.len() - 1 - i] };
        let o = at(0);
        let q = (1..p.len()).map(at).find(|q| *q != o).unwrap_or(o);
        (q[1] - o[1]).atan2(q[0] - o[0])
    };
    let mut out: Vec<Vec<usize>> = vec![vec![]; nodes.len()];
    for h in 0..nh { if alive[h / 2] { out[from(h)].push(h); } }
    let ang: Vec<f64> = (0..nh).map(angle).collect();
    for l in out.iter_mut() { l.sort_by(|&a, &b| ang[a].total_cmp(&ang[b])); }
    let dangling = out.iter().filter(|l| l.len() == 1).count();
    if dangling > 0 && crate::debug("bool") {
        for (n, l) in out.iter().enumerate().filter(|(_, l)| l.len() == 1).take(6) {
            let h = l[0];
            let same_v: Vec<(usize, P2)> = nodes.iter().enumerate().filter(|(_, x)| x.0 == nodes[n].0).map(|(i, x)| (i, x.1)).collect();
            let q = nodes[n].1;
            let near = items.iter().enumerate().filter(|(i, _)| *i != h / 2).map(|(i, it)| (it.1.windows(2).map(|w| crate::trim::pt_seg(q, w[0], w[1])).fold(f64::MAX, f64::min), i)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            let it = &items[near.1];
            eprintln!("     nearest other item edge {:?} at uv dist {:.2e}, its ends {:?} {:?} vertices {:?}", it.0, near.0, it.1[0], it.1[it.1.len() - 1], it.3);
            eprintln!("   dangling node {n} vertex {:?} uv {:?} item edge {:?} ({} pts, len uv {:.2e}) nodes of same vertex {same_v:?}", nodes[n].0, nodes[n].1, items[h / 2].0, items[h / 2].1.len(), { let p = &items[h / 2].1; p.windows(2).map(|q| (q[1][0] - q[0][0]).hypot(q[1][1] - q[0][1])).sum::<f64>() });
        }
    }
    let mut pos = vec![0usize; nh];
    for l in &out { for (k, &h) in l.iter().enumerate() { pos[h] = k; } }
    let next = |h: usize| { let l = &out[to(h)]; l[(pos[h ^ 1] + l.len() - 1) % l.len()] };
    let mut seen: Vec<bool> = (0..nh).map(|h| !alive[h / 2]).collect();
    let mut outer: Vec<(Vec<usize>, Vec<P2>)> = vec![];
    let mut holes: Vec<(Vec<usize>, Vec<P2>)> = vec![];
    for h0 in 0..nh {
        if seen[h0] { continue; }
        let (mut cyc, mut h) = (vec![], h0);
        while !seen[h] { seen[h] = true; cyc.push(h); h = next(h); }
        let poly: Vec<P2> = cyc.iter().flat_map(|&h| { let mut p = path(h); p.pop(); p }).collect();
        let a = area(&poly);
        if a > 0.0 { outer.push((cyc, poly)); } else if a < 0.0 { holes.push((cyc, poly)); }
    }
    // a point left of the longest segments of `poly`, strictly inside it, accepted by `ok`
    let probe = |poly: &[P2], ok: &dyn Fn(P2) -> bool| -> Option<P2> {
        let n = poly.len();
        let size = area(poly).abs().sqrt();
        let mut segs: Vec<(f64, usize)> = (0..n).map(|i| { let (a, b) = (poly[i], poly[(i + 1) % n]); ((b[0] - a[0]).hypot(b[1] - a[1]), i) }).filter(|x| x.0 > 0.0).collect();
        segs.sort_by(|x, y| y.0.total_cmp(&x.0));
        for f in [0.1, 0.03, 0.01, 1e-3, 1e-4, 1e-5] {
            for &(l, i) in segs.iter().take(8) {
                let (a, b) = (poly[i], poly[(i + 1) % n]);
                let d = f * size / l;
                let m = [(a[0] + b[0]) / 2.0 - (b[1] - a[1]) * d, (a[1] + b[1]) / 2.0 + (b[0] - a[0]) * d];
                if in_poly(m, poly) && ok(m) { return Some(m); }
            }
        }
        None
    };
    // regions: counter-clockwise cycles bounding face material (not the inside of a face hole)
    // a cycle through a boundary item has face material on its left exactly when it runs along the loop (forward half-edge);
    // a cycle of cuts only (a cut loop inside a region) is tested at a point
    let material = |c: &[usize], p: &[P2]| match c.iter().find(|&&h| h / 2 < nbi) { Some(&h) => h % 2 == 0, None => probe(p, &|m| tr.inside(m)).is_some() };
    let mut regs: Vec<(Vec<usize>, Vec<P2>, Vec<usize>)> = outer.into_iter().filter(|(c, p)| material(c, p)).map(|(c, p)| (c, p, vec![])).collect();
    // holes: clockwise cycles, owned by the smallest region containing a point just left of them (regions whose box
    // excludes the point cannot contain it)
    let rbox: Vec<([f64; 4], f64)> = regs.iter().map(|(_, p, _)| (p.iter().fold([f64::MAX, f64::MIN, f64::MAX, f64::MIN], |b, q| [b[0].min(q[0]), b[1].max(q[0]), b[2].min(q[1]), b[3].max(q[1])]), area(p))).collect();
    for (hi, (_, hp)) in holes.iter().enumerate() {
        let n = hp.len();
        let Some(i) = (0..n).max_by(|&i, &j| { let l = |i: usize| (hp[(i + 1) % n][0] - hp[i][0]).hypot(hp[(i + 1) % n][1] - hp[i][1]); l(i).total_cmp(&l(j)) }) else { continue };
        let (a, b) = (hp[i], hp[(i + 1) % n]);
        let d = 1e-7 / (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-300);
        let m = [(a[0] + b[0]) / 2.0 - (b[1] - a[1]) * d, (a[1] + b[1]) / 2.0 + (b[0] - a[0]) * d];
        let in_box = |r: usize| { let b = rbox[r].0; m[0] >= b[0] && m[0] <= b[1] && m[1] >= b[2] && m[1] <= b[3] };
        if let Some(r) = (0..regs.len()).filter(|&r| in_box(r) && in_poly(m, &regs[r].1)).min_by(|&x, &y| rbox[x].1.total_cmp(&rbox[y].1)) { regs[r].2.push(hi); }
    }
    let lp = |cyc: &[usize]| cyc.iter().filter(|&&h| items[h / 2].0 != no_edge()).map(|&h| (items[h / 2].0, items[h / 2].2 == (h % 2 == 0))).collect::<Vec<_>>();
    let regions = regs.iter().filter_map(|(c, p, hs)| {
        let hp: Vec<&Vec<P2>> = hs.iter().map(|&i| &holes[i].1).collect();
        let m = probe(p, &|m| !hp.iter().any(|h| in_poly(m, h)))?;
        Some(Region { loops: std::iter::once(lp(c)).chain(hs.iter().map(|&i| lp(&holes[i].0))).collect(), probe: m })
    }).collect();
    (regions, dangling)
}

/// 3D box of a face: boundary points and a surface grid over its UV box, padded
fn face_box(w: &Body, f: Id<Face>, tr: &Trim) -> [f64; 6] {
    let s = w.faces.get(f).surface.as_ref();
    let mut bb = [f64::MAX, f64::MIN, f64::MAX, f64::MIN, f64::MAX, f64::MIN];
    let mut add = |p: V| for k in 0..3 { bb[2 * k] = bb[2 * k].min(p[k]); bb[2 * k + 1] = bb[2 * k + 1].max(p[k]); };
    for it in tr.loops.iter().flatten() { for &p in &it.p { add(p); } }
    for i in 0..=8 { for j in 0..=8 {
        let q = [tr.bb[0] + (tr.bb[1] - tr.bb[0]) * i as f64 / 8.0, tr.bb[2] + (tr.bb[3] - tr.bb[2]) * j as f64 / 8.0];
        let r = tr.raw(q);
        add(s.ev(r[0], r[1]).p);
    } }
    let pad = 0.05 * (0..3).map(|k| bb[2 * k + 1] - bb[2 * k]).fold(0.0, f64::max) + 1e-6;
    for k in 0..3 { bb[2 * k] -= pad; bb[2 * k + 1] += pad; }
    bb
}
/// where an edge went: its pieces when split, and the edge it is one with (and whether it runs the same way)
type Alias = HashMap<Id<Edge>, (Id<Edge>, bool)>;
fn loops_of(w: &Body, f: Id<Face>, split: &HashMap<Id<Edge>, Vec<Id<Edge>>>, alias: &Alias) -> Vec<Vec<(Id<Edge>, bool)>> {
    w.faces.get(f).loops.iter().map(|&l| w.loops.get(l).coedges.iter().flat_map(|&c| {
        let ce = w.coedges.get(c);
        let subs = split.get(&ce.edge).cloned().unwrap_or_else(|| vec![ce.edge]);
        let v: Vec<(Id<Edge>, bool)> = if ce.sense { subs.into_iter().map(|e| (e, true)).collect() } else { subs.into_iter().rev().map(|e| (e, false)).collect() };
        v.into_iter().map(|(e, sense)| alias.get(&e).map_or((e, sense), |&(c, same)| (c, sense == same)))
    }).collect()).collect()
}

/// vertices of different bodies within `tol` are one vertex (the lowest id), so that bodies meeting in a point, along
/// an edge or over a face share the vertices there; `starts[k]` = first vertex of body k. Edges are rewired.
fn merge_vertices(w: &mut Body, starts: &[u32], tol: f64) {
    let n = w.vertices.len();
    let body_of = |v: usize| starts.partition_point(|&s| s as usize <= v) - 1;
    // only vertices inside the box of another body's vertices can meet one of its vertices
    let boxes: Vec<[f64; 6]> = (0..starts.len()).map(|k| {
        let r = starts[k] as usize..starts.get(k + 1).map_or(n, |&s| s as usize);
        r.fold([f64::MAX, f64::MIN, f64::MAX, f64::MIN, f64::MAX, f64::MIN], |b, v| { let p = w.vertices.get(Id::new(v)).p; [0, 1, 2].map(|a| [b[2 * a].min(p[a] - tol), b[2 * a + 1].max(p[a] + tol)]).concat().try_into().unwrap() })
    }).collect();
    let near_other = |v: usize, p: V| (0..boxes.len()).any(|k| k != body_of(v) && (0..3).all(|a| p[a] >= boxes[k][2 * a] && p[a] <= boxes[k][2 * a + 1]));
    let mut grid = Weld { tol, grid: HashMap::new() };
    let mut rep: Vec<Id<Vertex>> = w.vertices.ids().collect();
    for v in w.vertices.ids() {
        let p = w.vertices.get(v).p;
        if !near_other(v.ix(), p) { continue; }
        let k = grid.key(p);
        let mut best: Option<(f64, Id<Vertex>)> = None;
        for dx in -1..=1 { for dy in -1..=1 { for dz in -1..=1 {
            for &u in grid.grid.get(&[k[0] + dx, k[1] + dy, k[2] + dz]).into_iter().flatten() {
                let d = norm(sub(w.vertices.get(u).p, p));
                if body_of(u.ix()) != body_of(v.ix()) && d <= tol && best.map_or(true, |b| d < b.0) { best = Some((d, u)); }
            }
        } } }
        match best { Some((d, u)) => { rep[v.ix()] = u; let t = &mut w.vertices.get_mut(u).tol; *t = t.max(d); } None => grid.add(v, p) }
    }
    if rep.iter().enumerate().all(|(i, r)| r.ix() == i) { return; }
    for e in w.edges.ids().collect::<Vec<_>>() { let v = w.edges.get(e).v.map(|v| rep[v.ix()]); w.edges.get_mut(e).v = v; }
}

/// edges with the same end vertices along the same curve are one edge: for each of the later ones, the earliest it
/// equals and whether both run the same way. `by_ends` (live edges by their end vertices) keeps only the earliest.
fn alias_edges(w: &mut Body, by_ends: &mut HashMap<(u32, u32), Vec<Id<Edge>>>, tol: f64) -> Alias {
    let mid = |e: &Edge| e.curve.as_deref().map(|c| c.point(0.5 * (e.t[0] + e.t[1])));
    // the point `q` on the curve of `e`: its parameter
    let at = |e: &Edge, q: V| e.curve.as_deref().and_then(|c| { let t = t_of(c, q); (on_edge(e, c, t).is_some() && norm(sub(c.point(t), q)) <= tol).then_some(t) });
    let dir = |e: &Edge, t: f64| mulv(e.curve.as_ref().unwrap().ev(t).1, (e.t[1] - e.t[0]).signum());
    let mut alias = Alias::new();
    let mut keys: Vec<(u32, u32)> = by_ends.iter().filter(|(_, v)| v.len() > 1).map(|(k, _)| *k).collect();
    keys.sort_unstable();
    for k in keys {
        let mut kept: Vec<Id<Edge>> = vec![];
        for g in by_ends.remove(&k).unwrap() {
            let found = kept.iter().find_map(|&e| {
                let (ee, eg) = (w.edges.get(e), w.edges.get(g));
                let (me, mg) = (mid(ee)?, mid(eg)?);
                let (te, tg) = (at(ee, mg)?, at(eg, me)?);
                Some((e, dot(dir(ee, te), dir(eg, tg)) > 0.0))
            });
            match found {
                Some((e, same)) => { alias.insert(g, (e, same)); let t = w.edges.get(g).tol; let te = &mut w.edges.get_mut(e).tol; *te = te.max(t); }
                None => kept.push(g),
            }
        }
        by_ends.insert(k, kept);
    }
    alias
}

/// pairs of faces of different bodies whose boxes overlap, in (lower id, higher id) order: sweep over the boxes
/// sorted by their lower x
fn box_pairs(boxes: &[[f64; 6]], body: &[usize]) -> Vec<(usize, usize)> {
    let mut idx: Vec<usize> = (0..boxes.len()).collect();
    idx.sort_by(|&i, &j| boxes[i][0].total_cmp(&boxes[j][0]).then(i.cmp(&j)));
    let mut out = vec![];
    for (k, &i) in idx.iter().enumerate() {
        for &j in &idx[k + 1..] {
            if boxes[j][0] > boxes[i][1] { break; }
            if body[i] != body[j] && (1..3).all(|a| boxes[i][2 * a] <= boxes[j][2 * a + 1] && boxes[j][2 * a] <= boxes[i][2 * a + 1]) { out.push((i.min(j), i.max(j))); }
        }
    }
    out.sort_unstable();
    out
}

/// boolean of two closed bodies
pub fn boolean(a: &Body, b: &Body, op: Op, workers: usize) -> (Body, Stats) { boolean_many(a, &[b], op, workers) }
/// `boolean` reusing the face data of `cache` (pass the same cache along a sequence of operations)
pub fn boolean_with(a: &Body, b: &Body, op: Op, workers: usize, cache: &FaceCache) -> (Body, Stats) { boolean_many_with(a, &[b], op, workers, cache) }

/// `a` − (⋃ tools) for a difference, ⋃ of all bodies for a union, ⋂ of all for an intersection. Every face pair of
/// different bodies is intersected once, every face gets one arrangement, every region is classified against every
/// other body (bodies far from the probe are rejected by their boxes). A face of body k is kept when its region is
/// outside all other bodies (union), inside all (intersection), or for a difference: a face of `a` outside all tools,
/// a face of a tool inside `a` and outside the other tools (reversed).
///
/// Curves of three bodies meet in points that no pair of faces knows about, so in one pass no two of the bodies
/// that are cut against each other may overlap: tools whose boxes overlap are united first (a difference), bodies
/// whose boxes overlap likewise (a union), and an intersection of several bodies is the fold of the pairwise ones.
pub fn boolean_many(a: &Body, tools: &[&Body], op: Op, workers: usize) -> (Body, Stats) { boolean_many_with(a, tools, op, workers, &FaceCache::none()) }
/// `boolean_many` reusing the face data of `cache` (see `face_cache`); the result does not depend on the cache
pub fn boolean_many_with(a: &Body, tools: &[&Body], op: Op, workers: usize, cache: &FaceCache) -> (Body, Stats) {
    cache.begin();
    let r = if op == Op::Intersection && tools.len() > 1 {
        tools.iter().fold((a.clone(), Stats::default()), |(acc, _), t| many(&acc, &[t], op, workers, false, cache))
    } else { many(a, tools, op, workers, true, cache) };
    r
}

/// one pass; `unite`: first replace overlapping bodies by their unions (see `boolean_many`)
fn many(a: &Body, tools: &[&Body], op: Op, workers: usize, unite: bool, cache: &FaceCache) -> (Body, Stats) {
    let mut st = Stats::default();
    let clock = std::time::Instant::now();
    let lap = |what: &str| if crate::debug("time") { eprintln!("  {what}: {:.2} ms", clock.elapsed().as_secs_f64() * 1e3); };
    let mut w = a.clone();
    w.tol = tools.iter().fold(a.tol, |t, b| t.max(b.tol));
    let mut starts = vec![0u32];
    let mut vstarts = vec![0u32];
    for t in tools { vstarts.push(w.vertices.len() as u32); starts.push(append(&mut w, t)); }
    let weld_tol = w.tol.max(1e-7);
    merge_vertices(&mut w, &vstarts, weld_tol);
    let nb = starts.len();
    let faces: Vec<Id<Face>> = w.faces.ids().collect();
    let body: Vec<usize> = faces.iter().map(|f| starts.partition_point(|&s| s <= f.0) - 1).collect();
    let mut loops0: Vec<Vec<Vec<(Id<Edge>, bool)>>> = faces.iter().map(|&f| loops_of(&w, f, &HashMap::new(), &Alias::new())).collect();
    lap("merge, loops");
    let (trims, boxes): (Vec<Trim>, Vec<[f64; 6]>) = par::map(faces.len(), workers, |i| cache.get(&w, faces[i], &loops0[i], || {
        let t = cache.trim(&w, faces[i], &loops0[i]);
        let bb = face_box(&w, faces[i], &t);
        (t, bb)
    })).into_iter().unzip();
    lap("trims");
    // offset for the boundary rule: small against the model, large against the classification tolerance
    let diag = (0..3).map(|k| { let (lo, hi) = boxes.iter().fold((f64::MAX, f64::MIN), |(l, h), b| (l.min(b[2 * k]), h.max(b[2 * k + 1]))); (hi - lo).max(0.0).powi(2) }).sum::<f64>().sqrt();
    let eps = (1e-5 * diag).max(10.0 * CLASSIFY_TOL);
    if unite && op != Op::Intersection && nb > 2 {
        // bodies cut against each other: the tools of a difference, all bodies of a union
        let first = (op == Op::Difference) as usize;
        let bb: Vec<[f64; 6]> = (first..nb).map(|k| {
            let mut x = [f64::MAX, f64::MIN, f64::MAX, f64::MIN, f64::MAX, f64::MIN];
            for b in boxes.iter().zip(&body).filter(|(_, &bk)| bk == k).map(|(b, _)| b) { for c in 0..3 { x[2 * c] = x[2 * c].min(b[2 * c]); x[2 * c + 1] = x[2 * c + 1].max(b[2 * c + 1]); } }
            x
        }).collect();
        let mut dsu = Dsu::new(bb.len());
        for (i, j) in box_pairs(&bb, &(0..bb.len()).collect::<Vec<_>>()) { dsu.union(i as u32, j as u32); }
        let roots: Vec<u32> = (0..bb.len() as u32).map(|i| dsu.find(i)).collect();
        if roots.iter().enumerate().any(|(i, &r)| r != i as u32) {
            let all: Vec<&Body> = std::iter::once(a).chain(tools.iter().copied()).collect();
            let mut united: Vec<Body> = vec![];
            for i in (0..roots.len()).filter(|&i| roots[i] == i as u32) {
                let members: Vec<usize> = (0..roots.len()).filter(|&m| roots[m] == i as u32).map(|m| m + first).collect();
                united.push(members[1..].iter().fold(all[members[0]].clone(), |acc, &m| many(&acc, &[all[m]], Op::Union, workers, false, cache).0));
            }
            let head: Body = if first == 1 { a.clone() } else { united.remove(0) };
            return many(&head, &united.iter().collect::<Vec<_>>(), op, workers, false, cache);
        }
    }
    let pairs: Vec<(Id<Face>, Id<Face>)> = box_pairs(&boxes, &body).into_iter().map(|(i, j)| (faces[i], faces[j])).collect();
    st.pairs = pairs.len();
    lap("trims, boxes, pairs");
    let pieces: Vec<Piece> = par::map(pairs.len(), workers, |i| pair_pieces(&w, &trims, weld_tol, pairs[i].0, pairs[i].1)).into_iter().flatten().collect();
    st.pieces = pieces.len();
    lap(&format!("face-pair intersections (tol {:.1e}, weld {weld_tol:.1e})", w.tol));

    // vertices: every event point welded (existing vertices first), piece ends without events become vertices
    let mut weld = Weld { tol: weld_tol, grid: HashMap::new() };
    for (id, v) in w.vertices.iter() { weld.add(id, v.p); }
    let mut splits: HashMap<Id<Edge>, Vec<(f64, Id<Vertex>)>> = HashMap::new();
    let mut pverts: Vec<Vec<Option<Id<Vertex>>>> = vec![];
    for pc in &pieces {
        let n = pc.pts.len();
        let mut pv = vec![None; n];
        for i in 0..n {
            if pc.closed && i == n - 1 { pv[i] = pv[0]; continue; }
            if let Some(e0) = pc.ev[i].first() {
                let v = weld.get(&mut w, e0.p);
                for e in &pc.ev[i] {
                    // the vertex tolerance covers every edge end that meets here
                    let d = norm(sub(e.p, w.vertices.get(v).p));
                    let vt = &mut w.vertices.get_mut(v).tol;
                    *vt = vt.max(d);
                    splits.entry(e.e).or_default().push((e.t, v));
                }
                pv[i] = Some(v);
            } else if (!pc.closed && (i == 0 || i == n - 1)) || (pc.closed && i == 0 && pc.ev.iter().all(|e| e.is_empty())) {
                pv[i] = Some(weld.get(&mut w, pc.pts[i]));
            }
        }
        if pc.closed { pv[n - 1] = pv[0]; }
        pverts.push(pv);
    }
    // split edges at their event vertices
    let mut split: HashMap<Id<Edge>, Vec<Id<Edge>>> = HashMap::new();
    let mut ekeys: Vec<Id<Edge>> = splits.keys().copied().collect();
    ekeys.sort_unstable_by_key(|e| e.0);
    for e in ekeys {
        let ed = w.edges.get(e).clone();
        let span = ed.t[1] - ed.t[0];
        let mut sp: Vec<(f64, Id<Vertex>)> = splits[&e].iter().filter(|(_, v)| !ed.v.contains(v)).copied().collect();
        sp.sort_by(|x, y| ((x.0 - ed.t[0]) / span).total_cmp(&((y.0 - ed.t[0]) / span)));
        sp.dedup_by_key(|x| x.1);
        if sp.is_empty() { continue; }
        let mut cuts = vec![(ed.t[0], ed.v[0])];
        cuts.extend(sp);
        cuts.push((ed.t[1], ed.v[1]));
        let subs = cuts.windows(2).map(|c| w.edges.push(Edge { curve: ed.curve.clone(), v: [c[0].1, c[1].1], t: [c[0].0, c[1].0], tol: ed.tol, origin: ed.origin })).collect();
        split.insert(e, subs);
    }
    // live edges by end vertices, to identify curve pieces running along existing edges
    let mut by_ends: HashMap<(u32, u32), Vec<Id<Edge>>> = HashMap::new();
    let key = |a: Id<Vertex>, b: Id<Vertex>| (a.0.min(b.0), a.0.max(b.0));
    for (id, e) in w.edges.iter() { if !split.contains_key(&id) { by_ends.entry(key(e.v[0], e.v[1])).or_default().push(id); } }
    let alias = alias_edges(&mut w, &mut by_ends, weld_tol);
    let mut cuts: Vec<Vec<Id<Edge>>> = vec![vec![]; faces.len()];
    let mut cut_pts: HashMap<Id<Edge>, Vec<V>> = HashMap::new();
    // cut edges where the two surfaces only touch
    let mut tangent: std::collections::HashSet<Id<Edge>> = Default::default();
    for (pc, pv) in pieces.iter().zip(&pverts) {
        let idx: Vec<usize> = (0..pc.pts.len()).filter(|&i| pv[i].is_some()).collect();
        for s in idx.windows(2) {
            let (i, j) = (s[0], s[1]);
            let (va, vb) = (pv[i].unwrap(), pv[j].unwrap());
            let (pa, pb) = (w.vertices.get(va).p, w.vertices.get(vb).p);
            let mut p = pc.pts[i..=j].to_vec();
            p[0] = pa;
            *p.last_mut().unwrap() = pb;
            // a piece shorter than the weld tolerance that closes on one vertex is below model resolution
            if va == vb && p.windows(2).map(|q| norm(sub(q[1], q[0]))).sum::<f64>() <= weld_tol { continue; }
            // an exact piece runs along its curve over [ta, tb] (a period further on for a closed piece); the midpoint
            // is the curve's, a traced piece's the point at half its length along the polyline (its middle sample is an
            // end point when it has only its two ends)
            let range = pc.crv.as_ref().map(|c| {
                let ta = t_of(c.as_ref(), pa);
                let mut tb = t_of(c.as_ref(), pb);
                if c.periodic() { while tb <= ta + 1e-12 { tb += 2.0 * PI; } }
                [ta, tb]
            });
            let mid = match (&pc.crv, range) { (Some(c), Some(r)) => c.point(0.5 * (r[0] + r[1])), _ => half_way(&p) };
            let same = by_ends.get(&key(va, vb)).into_iter().flatten().copied().find(|&e| {
                let ed = w.edges.get(e);
                ed.curve.as_deref().map_or(false, |c| { let t = t_of(c, mid); on_edge(ed, c, t).is_some() && norm(sub(c.ev(t).0, mid)) < weld_tol.max(4.0 * SSI_SAG) })
            });
            // an identified edge serves these faces too: its tolerance covers their surfaces (tolerant modelling)
            if let Some(e) = same {
                let ed = w.edges.get(e);
                let c = ed.curve.clone().unwrap();
                let dev = tess(c.as_ref(), ed.t[0], ed.t[1], topo_sag(c.as_ref(), ed.t[0], ed.t[1])).into_iter().map(|t| c.point(t))
                    .map(|q| pc.f.iter().map(|&f| dist(w.faces.get(f).surface.as_ref(), q)).fold(0.0, f64::max)).fold(0.0, f64::max);
                let tol = &mut w.edges.get_mut(e).tol;
                *tol = tol.max(2.0 * dev);
            }
            let e = same.unwrap_or_else(|| {
                let (curve, t, dev): (Arc<dyn Crv>, [f64; 2], f64) = match (&pc.crv, range) {
                    // the exact curve lies on both surfaces: only the end vertices can be off it
                    (Some(c), Some(r)) => (c.clone(), r, norm(sub(c.point(r[0]), pa)).max(norm(sub(c.point(r[1]), pb)))),
                    _ => {
                        let (sa, sb) = (w.faces.get(pc.f[0]).surface.clone(), w.faces.get(pc.f[1]).surface.clone());
                        let dev = p.windows(2).flat_map(|q| [q[0], mulv(addv(q[0], q[1]), 0.5)]).map(|q| dist(sa.as_ref(), q).max(dist(sb.as_ref(), q))).fold(0.0, f64::max);
                        let c = PolyC::new(p.clone());
                        let t = [0.0, c.range().1];
                        (Arc::new(c), t, dev)
                    }
                };
                st.cut_edges += 1;
                let e = w.edges.push(Edge { curve: Some(curve), v: [va, vb], t, tol: (2.0 * dev).max(w.tol), origin: Origin { op: OP_BOOLEAN, src: 0 } });
                by_ends.entry(key(va, vb)).or_default().push(e);
                e
            });
            // the arrangement samples a new exact cut edge at the points its piece already has
            if same.is_none() && pc.crv.is_some() { cut_pts.entry(e).or_insert(p); }
            // a contact cut (also one that is an existing edge, e.g. a cylinder's seam on a touching plane)
            if pc.tangent { tangent.insert(e); }
            for f in pc.f { if !cuts[f.ix()].contains(&e) { cuts[f.ix()].push(e); } }
        }
    }

    lap("vertices, splits, cut edges");
    // per face: arrangement, classification against the other bodies, selection
    // a face whose boundary edges were split gets new loops (and a new trim); cuts alone keep both
    let resplit: Vec<bool> = loops0.iter().map(|l| l.iter().flatten().any(|(e, _)| split.contains_key(e) || alias.contains_key(e))).collect();
    let touched: Vec<bool> = (0..faces.len()).map(|i| !cuts[i].is_empty() || resplit[i]).collect();
    for (i, &f) in faces.iter().enumerate() { if resplit[i] { loops0[i] = loops_of(&w, f, &split, &alias); } }
    let sols: Vec<Solid> = (0..nb).map(|k| {
        let r = starts[k] as usize..starts.get(k + 1).map_or(faces.len(), |&s| s as usize);
        Solid::new(&w, &faces[r.clone()], &trims[r.clone()], &boxes[r])
    }).collect();
    let debug = crate::debug("bool");
    let res: Vec<(Vec<(Region, bool)>, usize, usize, usize)> = par::map(faces.len(), workers, |i| {
        let f = faces[i];
        let fc = w.faces.get(f);
        let s = fc.surface.as_ref();
        // an untouched face away from every other body is outside all of them: kept whole or dropped, by the rule
        if !touched[i] && (0..nb).filter(|&j| j != body[i]).all(|j| !sols[j].near(&boxes[i])) {
            let kept = match (op, body[i] > 0) { (Op::Union, _) | (Op::Difference, false) => vec![(Region { loops: loops0[i].clone(), probe: [0.0; 2] }, false)], _ => vec![] };
            return (kept, 1, 0, 0);
        }
        let own;
        let tr = if resplit[i] { own = cache.trim(&w, f, &loops0[i]); &own } else { &trims[i] };
        let bnd: Vec<Id<Edge>> = loops0[i].iter().flatten().map(|x| x.0).collect();
        let cs: Vec<Id<Edge>> = cuts[i].iter().copied().filter(|e| !bnd.contains(e)).collect();
        let (regions, dangling) = arrange(&w, s, tr, &cs, &cut_pts, &tangent);
        let (n, mut on) = (regions.len(), 0);
        if debug { eprintln!("face {i} (src {}) loops {} cuts {} regions {n} dangling {dangling} trim bb {:?}", fc.origin.src, loops0[i].len(), cs.len(), tr.bb); }
        let kept = regions.into_iter().filter_map(|r| {
            let q = tr.raw(r.probe);
            let d = s.ev(q[0], q[1]);
            let mut on_bodies = vec![];
            for j in (0..nb).filter(|&j| j != body[i]) {
                let side = sols[j].side(d.p, CLASSIFY_TOL);
                if debug { eprintln!("   region loops {} probe {:?} p {:?} vs body {j} -> {side:?}", r.loops.len(), r.probe, d.p); }
                if side == Side::On { on_bodies.push(j); } else if !keeps(op, body[i], j, side == Side::In) { return None; }
            }
            if on_bodies.is_empty() { return Some((r, op == Op::Difference && body[i] > 0)); }
            // on the boundary of other bodies (coincident faces): decided by the material on both sides of the region.
            // The bodies whose boundary holds the region have the same face there: only the lowest body keeps it.
            if body[i] > on_bodies[0] { return None; }
            let n = unit(cross(d.u, d.v));
            let n = if fc.sense { n } else { mulv(n, -1.0) };
            // per body: contains the point `eps` behind / in front of the region (its own body: behind only)
            let near = |k: f64| -> Option<Vec<bool>> {
                let q = addv(d.p, mulv(n, k * eps));
                (0..nb).map(|j| if j == body[i] { Some(k < 0.0) } else { match sols[j].side(if on_bodies.contains(&j) { q } else { d.p }, CLASSIFY_TOL) { Side::On => None, s => Some(s == Side::In) } }).collect()
            };
            let Some((minus, plus)) = near(-1.0).zip(near(1.0)) else { on += 1; return None };
            boundary_rule(op, &minus, &plus).map(|flip| (r, flip))
        }).collect();
        (kept, n, dangling, on)
    });

    lap("arrangements + classification");
    // result body
    let mut r = Body { tol: w.tol, ..Default::default() };
    let mut vmap: HashMap<Id<Vertex>, Id<Vertex>> = HashMap::new();
    let mut emap: HashMap<Id<Edge>, Id<Edge>> = HashMap::new();
    let mut shell = vec![];
    for (i, (kept, n, dangling, on)) in res.into_iter().enumerate() {
        st.regions += n; st.dangling += dangling; st.on += on; st.kept += kept.len();
        let fc = w.faces.get(faces[i]);
        for (reg, flip) in kept {
            let mut loops = vec![];
            for mut l in reg.loops {
                if flip { l.reverse(); for c in l.iter_mut() { c.1 = !c.1; } }
                let mut coedges = vec![];
                for (e, sense) in l {
                    let ne = *emap.entry(e).or_insert_with(|| {
                        let mut ed = w.edges.get(e).clone();
                        ed.v = ed.v.map(|v| *vmap.entry(v).or_insert_with(|| r.vertices.push(w.vertices.get(v).clone())));
                        r.edges.push(ed)
                    });
                    coedges.push(r.coedges.push(Coedge { edge: ne, sense }));
                }
                loops.push(r.loops.push(Loop { coedges }));
            }
            shell.push(r.faces.push(Face { surface: fc.surface.clone(), sense: fc.sense != flip, loops, tol: fc.tol, origin: fc.origin }));
        }
    }
    r.shells.push(Shell { faces: shell, closed: true });
    lap("result");
    (r, st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::make::{block, cylinder};
    const X: V = [1.0, 0.0, 0.0];
    const Y: V = [0.0, 1.0, 0.0];
    const Z: V = [0.0, 0.0, 1.0];
    const O: V = [0.0; 3];

    fn run(name: &str, a: Body, b: Body, op: Op, want: f64, nonmanifold: usize) {
        let t0 = std::time::Instant::now();
        let (r, st) = boolean(&a, &b, op, 4);
        let faces: Vec<Id<Face>> = r.faces.ids().collect();
        let (v, bad) = crate::mesh::volume(&r, &faces);
        let rep = crate::check::check(&r, 5, 4);
        let rel = (v - want).abs() / want;
        eprintln!("{name:<40} {} | volume {v:.6} vs {want:.6} (rel {rel:.1e}) | {st:?} | {rep:?} | {:.0} ms", r.stats(), t0.elapsed().as_secs_f64() * 1e3);
        assert_eq!(st.dangling, 0, "{name}: dangling cut ends");
        assert_eq!(st.on, 0, "{name}: unclassified regions");
        assert_eq!(bad, 0, "{name}: triangulation lost area");
        assert_eq!(rep.violations(), 0, "{name}: checker {rep:?}");
        assert_eq!(rep.nonmanifold, nonmanifold, "{name}: non-manifold edges");
        assert!(rel < 1e-4, "{name}: volume {v} vs {want}");
    }
    /// the boundary rule (regions on other bodies' boundaries) agrees with the single-probe rule on regions that are on
    /// no other body's boundary: every operation, number of bodies, own body and combination of containing bodies
    #[test] fn boundary_rule_agrees_with_the_probe_rule_on_generic_regions() {
        for op in [Op::Union, Op::Intersection, Op::Difference] {
            for nb in 2..=4usize {
                for own in 0..nb {
                    for mask in 0..1u32 << nb {
                        let inside: Vec<bool> = (0..nb).map(|j| mask >> j & 1 == 1).collect();
                        let probe = (0..nb).filter(|&j| j != own).all(|j| keeps(op, own, j, inside[j])).then_some(op == Op::Difference && own > 0);
                        let (minus, plus): (Vec<bool>, Vec<bool>) = (0..nb).map(|j| if j == own { (true, false) } else { (inside[j], inside[j]) }).unzip();
                        assert_eq!(boundary_rule(op, &minus, &plus), probe, "{op:?} bodies {nb} own {own} inside {inside:?}");
                    }
                }
            }
        }
    }
    #[test] fn s1_disjoint_union() { run("S1 cube U far cube", block(O, [1.0; 3]), block([10.0, 0.0, 0.0], [1.0; 3]), Op::Union, 16.0, 0) }
    #[test] fn s2_cylinder_alone() { run("S2 cylinder U far cube", cylinder(O, 0.5, 2.0, X, Y, Z), block([10.0, 0.0, 0.0], [1.0; 3]), Op::Union, 8.0 + PI, 0) }
    #[test] fn b1_through_hole() { run("B1 cube - cylinder r0.5", block(O, [1.0; 3]), cylinder(O, 0.5, 2.0, X, Y, Z), Op::Difference, 8.0 - PI * 0.5, 0) }
    #[test] fn b2_offset_cubes() { run("B2 cube U offset cube", block(O, [1.0; 3]), block([0.5; 3], [1.0; 3]), Op::Union, 16.0 - 1.5f64.powi(3), 0) }
    #[test] fn b3_steinmetz() { run("B3 cyl ^ cyl (Steinmetz)", cylinder(O, 1.0, 2.0, X, Y, Z), cylinder(O, 1.0, 2.0, Y, Z, X), Op::Intersection, 16.0 / 3.0, 0) }
    #[test] fn b4_tangent_hole() { run("B4 cube - cylinder r1 (tangent)", block(O, [1.0; 3]), cylinder(O, 1.0, 2.0, X, Y, Z), Op::Difference, 8.0 - 2.0 * PI, 4) }
    #[test] fn b5_axis_on_face() { run("B5 cube ^ cylinder on face x=1", block(O, [1.0; 3]), cylinder(X, 0.8, 2.0, X, Y, Z), Op::Intersection, PI * 0.64, 0) }
}

