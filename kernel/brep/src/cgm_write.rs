//! `Body` to CGM IR v2 bytes (the layout `cgm::Model::read` reads), with the p-curves computed.
//!
//! Surfaces: plane, cylinder, cone, sphere and torus (kinds 1, 2, 6, 3, 4), through placements. A p-curve that is a
//! straight line in UV (kind 1) or a circle in an isotropic plane (kind 2) is written exactly; any other is a C1 cubic
//! Hermite curve (kind 3) refined until its sampled distance from the edge is within the tolerance, and that distance
//! is in the loss list. A face on any other surface, or with an edge that has neither a curve nor two vertices, is not
//! written: it goes to the IR's skipped records and the loss list names it.
use crate::cgm::{Hermite, Model};
use crate::fit::Losses;
use crate::geom::*;
use crate::nurbs::Crv;
use crate::topo::*;
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Options {
    /// largest distance of a fitted p-curve from its edge (model units)
    pub tol: f64,
}
impl Default for Options { fn default() -> Self { Options { tol: 1e-6 } } }

pub struct Written { pub bytes: Vec<u8>, pub losses: Losses, pub faces: usize, pub skipped: usize }

/// an IR surface with the inverse of its parametrization
struct Quad { kind: u32, p: Vec<f64>, inv: Inv, s: Arc<dyn Surf> }
enum Inv {
    Plane { o: V, a: V, b: V },
    Cyl { o: V, x: V, y: V, z: V, su: f64 },
    Cone { o: V, x: V, y: V, z: V, su: f64, sa: f64, ca: f64 },
    Sphere { o: V, x: V, y: V, z: V, k: f64 },
    Torus { o: V, x: V, y: V, z: V, big: f64, r: f64 },
}

/// angle of (x, y) mapped to the branch nearest `near` (a whole number of `per` away)
fn near(v: f64, near: f64, per: f64) -> f64 { v + ((near - v) / per).round() * per }

impl Quad {
    fn periods(&self) -> [f64; 2] {
        match self.inv {
            Inv::Plane { .. } => [0.0, 0.0],
            Inv::Cyl { su, .. } | Inv::Cone { su, .. } => [TAU * su, 0.0],
            Inv::Sphere { k, .. } => [TAU * k, 0.0],
            Inv::Torus { big, r, .. } => [TAU * big, TAU * r],
        }
    }
    /// (u, v) of a point of the surface; u is None where it is free (a pole, an apex, the torus axis)
    fn inverse(&self, p: V) -> (Option<f64>, f64) {
        let ang = |w: V, x: V, y: V| { let (a, b) = (dot(w, x), dot(w, y)); (b.atan2(a), a.hypot(b)) };
        match &self.inv {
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
                ((rho > 1e-12 * (1.0 + v.abs())).then_some(su * a), v)
            }
            Inv::Sphere { o, x, y, z, k } => {
                let w = sub(p, *o);
                let (a, rho) = ang(w, *x, *y);
                ((rho > 1e-12 * norm(w)).then_some(k * a), k * dot(w, *z).atan2(rho))
            }
            Inv::Torus { o, x, y, z, big, r } => {
                let w = sub(p, *o);
                let (a, rho) = ang(w, *x, *y);
                ((rho > 1e-12 * (big + r)).then_some(big * a), r * dot(w, *z).atan2(rho - big))
            }
        }
    }
    /// continuous parameters of `p` on the branch nearest `at`; a free u keeps `at`'s
    fn uv_near(&self, p: V, at: [f64; 2]) -> [f64; 2] {
        let per = self.periods();
        let (u, v) = self.inverse(p);
        [u.map_or(at[0], |u| if per[0] > 0.0 { near(u, at[0], per[0]) } else { u }), if per[1] > 0.0 { near(v, at[1], per[1]) } else { v }]
    }
    /// continuous parameters along a run of points
    fn track(&self, pts: &[V]) -> Vec<[f64; 2]> {
        let first = pts.iter().find_map(|&p| self.inverse(p).0).unwrap_or(0.0);
        let mut at = [first, self.inverse(pts[0]).1];
        pts.iter().map(|&p| { at = self.uv_near(p, at); at }).collect()
    }
}

fn cat(parts: &[&[f64]]) -> Vec<f64> { parts.concat() }

/// the IR surface of a body surface after the placement `rg`, or why there is none
fn quad(s: &dyn Surf, rg: &Rigid) -> Result<Quad, String> {
    let make = |kind: u32, p: Vec<f64>, inv: Inv| -> Result<Quad, String> {
        let s = Model::default().surface_from(kind, &p)?;
        Ok(Quad { kind, p, inv, s })
    };
    let frame = |o: V, x: V, y: V, z: V| (rg.pt(o), rg.dir(x), rg.dir(y), rg.dir(z));
    match s.kind() {
        SurfKind::Plane { o, a, b } => { let (o, a, b) = (rg.pt(o), rg.dir(a), rg.dir(b)); make(1, cat(&[&o, &a, &b]), Inv::Plane { o, a, b }) }
        SurfKind::Cylinder { o, x, y, z, r } => {
            let (o, x, y, _) = frame(o, x, y, z);
            make(2, cat(&[&o, &x, &y, &[r, r]]), Inv::Cyl { o, x, y, z: unit(cross(x, y)), su: r })
        }
        SurfKind::Cone { apex, x, y, z, t } => {
            // the IR cone grows with its axis: a cone whose radius falls along z has its axis reversed
            let (o, x, y, z) = frame(apex, x, y, z);
            let z = if t < 0.0 { mulv(z, -1.0) } else { z };
            let a = 1.0f64.atan2(t.abs());
            make(6, cat(&[&o, &x, &y, &z, &[a, 0.0, 1.0]]), Inv::Cone { o, x, y, z, su: 1.0, sa: a.sin(), ca: a.cos() })
        }
        SurfKind::Sphere { c, x, y, z, r } => {
            let (o, x, y, z) = frame(c, x, y, z);
            make(3, cat(&[&o, &mulv(x, r), &mulv(y, r), &mulv(z, r), &[r]]), Inv::Sphere { o, x, y, z, k: r })
        }
        SurfKind::Torus { c, x, y, z, big, r } => {
            let (o, x, y, z) = frame(c, x, y, z);
            make(4, cat(&[&o, &x, &y, &z, &[big, r]]), Inv::Torus { o, x, y, z, big, r })
        }
        SurfKind::Placed { s, r, t } => quad(s, &rg.after(&Rigid { r: *r, t })),
        _ => Err("a surface without a plane, cylinder, cone, sphere or torus form".into()),
    }
}

/// number of samples along an edge for the tests of its p-curve form
const SAMPLES: usize = 32;
const NODES_MAX: usize = 400;

/// a p-curve: IR kind, parameters, parameter range; `dev` is the largest distance from the edge when it is a fit
struct Pc { kind: u32, p: Vec<f64>, t: [f64; 2], fit_dev: Option<f64> }

/// the p-curve of an edge, given as `ev(s) = (point, derivative)` for s in [0, 1] (edge direction), on `q`
fn pcurve(q: &Quad, ev: &dyn Fn(f64) -> (V, V), tol: f64) -> Pc {
    let pts: Vec<V> = (0..=SAMPLES).map(|k| ev(k as f64 / SAMPLES as f64).0).collect();
    let uv = q.track(&pts);
    let size = pts.iter().fold(1e-300f64, |m, p| m.max(norm(sub(*p, pts[0]))));
    let exact = 1e-9 * size;
    // the largest distance of the surface point at the form's parameter nearest each sample from that sample
    let dev = |at: &dyn Fn(usize) -> [f64; 2]| (0..pts.len()).map(|k| { let w = at(k); norm(sub(q.s.point(w[0], w[1]), pts[k])) }).fold(0.0, f64::max);
    // a straight line in UV
    let d = [uv[SAMPLES][0] - uv[0][0], uv[SAMPLES][1] - uv[0][1]];
    let len2 = d[0] * d[0] + d[1] * d[1];
    if len2 > 0.0 {
        let frac = |w: [f64; 2]| ((w[0] - uv[0][0]) * d[0] + (w[1] - uv[0][1]) * d[1]) / len2;
        let on = |k: usize| { let f = frac(uv[k]); [uv[0][0] + f * d[0], uv[0][1] + f * d[1]] };
        if dev(&on) <= exact { return Pc { kind: 1, p: vec![uv[0][0], uv[0][1], d[0], d[1]], t: [0.0, 1.0], fit_dev: None }; }
    }
    if let Some(c) = plane_circle(q, &uv, exact) { return c; }
    hermite(q, ev, &uv, tol)
}

/// a circle of the plane's UV (an isotropic plane): kind 2, `t / (r s)` the angle
fn plane_circle(q: &Quad, uv: &[[f64; 2]], exact: f64) -> Option<Pc> {
    let Inv::Plane { a, b, .. } = q.inv else { return None };
    if (dot(a, a) - dot(b, b)).abs() > 1e-12 * dot(a, a) || dot(a, b).abs() > 1e-12 * dot(a, a) { return None; }
    // the circle through the first, middle and last sample
    let (p, m, e) = (uv[0], uv[uv.len() / 2], uv[uv.len() - 1]);
    let (ax, ay, bx, by) = (m[0] - p[0], m[1] - p[1], e[0] - p[0], e[1] - p[1]);
    let det = 2.0 * (ax * by - ay * bx);
    if det.abs() < 1e-14 * (ax.hypot(ay) * bx.hypot(by)).max(1e-300) { return None; }
    let (sa, sb) = (ax * ax + ay * ay, bx * bx + by * by);
    let c = [p[0] + (by * sa - ay * sb) / det, p[1] + (ax * sb - bx * sa) / det];
    let r = (p[0] - c[0]).hypot(p[1] - c[1]);
    // the angle grows along the samples, without jumps
    let mut ang = vec![(p[1] - c[1]).atan2(p[0] - c[0])];
    for w in &uv[1..] { let t = (w[1] - c[1]).atan2(w[0] - c[0]); ang.push(near(t, *ang.last().unwrap(), TAU)); }
    let sweep = ang[ang.len() - 1] - ang[0];
    if sweep == 0.0 { return None; }
    let monotone = ang.windows(2).all(|w| (w[1] - w[0]) * sweep >= 0.0);
    let s = sweep.signum();
    let at = |k: usize| [c[0] + r * ang[k].cos(), c[1] + r * ang[k].sin()];
    let off = (0..uv.len()).map(|k| { let (x, y) = (at(k), uv[k]); (x[0] - y[0]).hypot(x[1] - y[1]) }).fold(0.0, f64::max);
    // the plane's UV is scaled by |a|: the distance in space
    (monotone && off * dot(a, a).sqrt() <= exact).then(|| Pc { kind: 2, p: vec![c[0], c[1], r, s], t: [ang[0] * r * s, ang[ang.len() - 1] * r * s], fit_dev: None })
}

/// C1 cubic Hermite p-curve over s in [0, 1] (kind 3), nodes added where the sampled distance exceeds `tol`
fn hermite(q: &Quad, ev: &dyn Fn(f64) -> (V, V), uv0: &[[f64; 2]], tol: f64) -> Pc {
    let mut nodes: Vec<(f64, [f64; 2])> = (0..=8).map(|k| (k as f64 / 8.0, uv0[k * SAMPLES / 8])).collect();
    // parameters and their rate along the edge at s, on the branch nearest `at`
    let node = |s: f64, at: [f64; 2]| -> ([f64; 2], [f64; 2]) {
        let (p, dp) = ev(s);
        let w = q.uv_near(p, at);
        let e = q.s.ev1(w[0], w[1]);
        let (a, b, c) = (dot(e.u, e.u), dot(e.u, e.v), dot(e.v, e.v));
        let det = a * c - b * b;
        if det > 1e-12 * a * c {
            let (r1, r2) = (dot(e.u, dp), dot(e.v, dp));
            (w, [(c * r1 - b * r2) / det, (a * r2 - b * r1) / det])
        } else {
            // singular (a pole): the rate from a step inside the interval
            let h = if s < 0.5 { 1e-6 } else { -1e-6 };
            let w2 = q.uv_near(ev(s + h).0, w);
            (w, [(w2[0] - w[0]) / h, (w2[1] - w[1]) / h])
        }
    };
    loop {
        let mut data: Vec<(f64, [f64; 2], [f64; 2])> = vec![];
        for &(s, w) in &nodes { let (w, d) = node(s, w); data.push((s, w, d)); }
        let n = data.len();
        let h = Hermite {
            k: data.iter().map(|d| d.0).collect(), dim: 2,
            p: data.iter().flat_map(|d| d.1).collect(), d1: data.iter().flat_map(|d| d.2).collect(), d2: None,
        };
        // distance of the curve from the edge at the middle of each interval and the quarter points
        let mut bad = vec![];
        let mut worst = 0.0f64;
        for i in 0..n - 1 {
            let mut e = 0.0f64;
            for f in [0.125, 0.375, 0.625, 0.875] {
                let s = data[i].0 + f * (data[i + 1].0 - data[i].0);
                let mut w = [0.0; 2];
                h.eval(s, &mut w);
                e = e.max(norm(sub(q.s.point(w[0], w[1]), ev(s).0)));
            }
            worst = worst.max(e);
            if e > tol { bad.push(i); }
        }
        if bad.is_empty() || n + bad.len() > NODES_MAX {
            let mut p = vec![n as f64];
            p.extend(&h.k);
            p.extend((0..n).map(|i| h.p[2 * i]));
            p.extend((0..n).map(|i| h.p[2 * i + 1]));
            p.extend((0..n).map(|i| h.d1[2 * i]));
            p.extend((0..n).map(|i| h.d1[2 * i + 1]));
            p.push(0.0);
            return Pc { kind: 3, p, t: [0.0, 1.0], fit_dev: Some(worst) };
        }
        let mut next = vec![];
        for i in 0..n {
            next.push((data[i].0, data[i].1));
            if bad.contains(&i) {
                let s = 0.5 * (data[i].0 + data[i + 1].0);
                let mut w = [0.0; 2];
                h.eval(s, &mut w);
                next.push((s, q.uv_near(ev(s).0, w)));
            }
        }
        nodes = next;
    }
}

struct Bin(Vec<u8>);
impl Bin {
    fn u32(&mut self, x: usize) { self.0.extend((x as u32).to_le_bytes()); }
    fn i32(&mut self, x: i32) { self.0.extend(x.to_le_bytes()); }
    fn f64s(&mut self, v: &[f64]) { for x in v { self.0.extend(x.to_le_bytes()); } }
}

struct Ir {
    surfaces: Vec<(u32, Vec<f64>)>,
    pcurves: Vec<(u32, usize, Vec<f64>)>,
    edges: Vec<[usize; 2]>,
    /// (p-curve, edge, sense, t0, t1)
    coedges: Vec<(usize, usize, i32, f64, f64)>,
    loops: Vec<(usize, usize)>,
    /// (surface, first loop, loops, id)
    faces: Vec<(usize, usize, usize, usize)>,
    shells: Vec<(bool, Vec<(usize, i32)>)>,
    skipped: Vec<(usize, String)>,
}

/// the IR bytes of a body
pub fn write(b: &Body, o: &Options) -> Result<Written, String> {
    let mut losses = Losses::default();
    let mut ir = Ir { surfaces: vec![], pcurves: vec![], edges: vec![], coedges: vec![], loops: vec![], faces: vec![], shells: vec![], skipped: vec![] };
    let mut quads: HashMap<usize, Result<(usize, Arc<Quad>), String>> = HashMap::new();
    let mut edge_ix: HashMap<Id<Edge>, usize> = HashMap::new();
    let mut vert_ix: HashMap<Id<Vertex>, usize> = HashMap::new();
    let mut face_ix: HashMap<Id<Face>, usize> = HashMap::new();
    for (sid, sh) in b.shells.iter() {
        let mut members = vec![];
        let mut whole = sh.closed;
        for &f in &sh.faces {
            let fc = b.faces.get(f);
            let key = Arc::as_ptr(&fc.surface) as *const () as usize;
            let q = quads.entry(key).or_insert_with(|| quad(fc.surface.as_ref(), &Rigid::ID).map(|q| { ir.surfaces.push((q.kind, q.p.clone())); (ir.surfaces.len() - 1, Arc::new(q)) })).clone();
            let written = q.and_then(|(si, q)| write_face(b, f, si, &q, o, &mut ir, &mut edge_ix, &mut vert_ix, &mut losses));
            match written {
                Ok((fi, sense)) => { face_ix.insert(f, fi); members.push((fi, sense)); }
                Err(why) => {
                    whole = false;
                    losses.add("face not written (no IR form for its surface or edges)", 0.0);
                    ir.skipped.push((f.ix(), why));
                }
            }
        }
        let _ = sid;
        ir.shells.push((whole, members));
    }
    let mut w = Bin(b"CGMIR\0\0\x02".to_vec());
    for n in [ir.surfaces.len(), ir.pcurves.len(), vert_ix.len(), ir.edges.len(), ir.coedges.len(), ir.loops.len(), ir.faces.len(), ir.shells.len(), 1, ir.skipped.len()] { w.u32(n); }
    for (i, (k, p)) in ir.surfaces.iter().enumerate() { w.u32(*k as usize); w.u32(i); w.u32(p.len()); w.f64s(p); }
    for (i, (k, s, p)) in ir.pcurves.iter().enumerate() { w.u32(*k as usize); w.u32(*s); w.u32(i); w.u32(p.len()); w.f64s(p); }
    for (i, e) in ir.edges.iter().enumerate() { w.u32(e[0]); w.u32(e[1]); w.u32(i); }
    for &(pc, e, sense, t0, t1) in &ir.coedges { w.u32(pc); w.u32(e); w.i32(sense); w.u32(0); w.f64s(&[t0, t1]); }
    for &(a, n) in &ir.loops { w.u32(a); w.u32(n); }
    for &(s, l0, nl, id) in &ir.faces { w.u32(s); w.i32(1); w.u32(l0); w.u32(nl); w.u32(id); }
    for (i, (solid, fs)) in ir.shells.iter().enumerate() { w.u32(i); w.u32(*solid as usize); w.u32(fs.len()); for &(f, s) in fs { w.u32(f); w.i32(s); } }
    // one body holding every shell, listed so that the mesher shows them
    w.u32(0); w.u32(0b10); w.u32(ir.shells.len());
    for i in 0..ir.shells.len() { w.u32(i); }
    for (id, why) in &ir.skipped { w.u32(*id); w.u32(0); w.u32(why.len()); w.0.extend(why.as_bytes()); }
    Ok(Written { bytes: w.0, losses, faces: ir.faces.len(), skipped: ir.skipped.len() })
}

/// the face's coedges with their p-curves; returns the IR face and its shell sense
#[allow(clippy::too_many_arguments)]
fn write_face(b: &Body, f: Id<Face>, si: usize, q: &Quad, o: &Options, ir: &mut Ir, edges: &mut HashMap<Id<Edge>, usize>, verts: &mut HashMap<Id<Vertex>, usize>, losses: &mut Losses) -> Result<(usize, i32), String> {
    let fc = b.faces.get(f);
    // the body's surface normal against the IR surface's at a point of the boundary tells whether the IR surface runs the other way
    let flip = normals_oppose(b, f, q).ok_or("no boundary point with a normal")?;
    let sense = if fc.sense ^ flip { -1 } else { 1 };
    let mut loops = vec![];
    let (first_coedge, first_pc) = (ir.coedges.len(), ir.pcurves.len());
    let (n_edges, n_verts) = (ir.edges.len(), verts.len());
    let mut done = || -> Result<(), String> {
        for (k, l) in fc.loops.iter().enumerate() {
            let start = ir.coedges.len();
            let mut items = vec![];
            for &c in &b.loops.get(*l).coedges {
                let ce = b.coedges.get(c);
                let e = b.edges.get(ce.edge);
                let ei = match edges.get(&ce.edge) {
                    Some(&i) => i,
                    None => {
                        let v = e.v.map(|v| { let n = verts.len(); *verts.entry(v).or_insert(n) });
                        ir.edges.push(v);
                        edges.insert(ce.edge, ir.edges.len() - 1);
                        ir.edges.len() - 1
                    }
                };
                items.push((edge_pcurve(b, e, q, o.tol, losses)?, ei, ce.sense));
            }
            // the outer loop runs counter-clockwise about the outward normal, which is the IR surface's when the shell sense is -1
            let mut pcs: Vec<Pc> = items.iter_mut().map(|i| std::mem::replace(&mut i.0, Pc { kind: 0, p: vec![], t: [0.0; 2], fit_dev: None })).collect();
            align_loop(q, &mut pcs, &items.iter().map(|i| i.2).collect::<Vec<_>>(), (k == 0) == (sense == -1));
            for (pc, (_, ei, fwd)) in pcs.into_iter().zip(items) {
                if let Some(d) = pc.fit_dev { losses.add("p-curve fitted by a Hermite spline", d); }
                ir.pcurves.push((pc.kind, si, pc.p));
                ir.coedges.push((ir.pcurves.len() - 1, ei, if fwd { 1 } else { -1 }, pc.t[0], pc.t[1]));
            }
            loops.push((start, ir.coedges.len() - start));
        }
        Ok(())
    };
    if let Err(e) = done() {
        // nothing of the face stays
        ir.coedges.truncate(first_coedge);
        ir.pcurves.truncate(first_pc);
        ir.edges.truncate(n_edges);
        edges.retain(|_, &mut i| i < n_edges);
        verts.retain(|_, &mut i| i < n_verts);
        return Err(e);
    }
    let l0 = ir.loops.len();
    ir.loops.extend(loops.iter().copied());
    ir.faces.push((si, l0, loops.len(), f.ix()));
    // the outward normal of the face is -sense (Su x Sv) in the IR's shell records
    Ok((ir.faces.len() - 1, sense))
}

impl Pc {
    fn curve(&self) -> crate::cgm::PCurve { crate::cgm::pcurve(self.kind, &self.p).expect("a p-curve this writer made") }
    fn shift(&mut self, d: [f64; 2]) {
        match self.kind {
            1 => { self.p[0] += d[0]; self.p[1] += d[1]; }
            3 => { let n = self.p[0] as usize; for i in 0..n { self.p[1 + n + i] += d[0]; self.p[1 + 2 * n + i] += d[1]; } }
            _ => {}
        }
    }
}

/// Moves the p-curves of a loop by whole periods so that they chain, as the mesher chains them: a junction at a free
/// parameter (a pole, an apex) is no step of the boundary and keeps the stored values, so the runs between such
/// junctions are placed so that the ring has the orientation `ccw` (the face lies on its left): the least movement
/// that does. Without it two faces on one sphere could both enclose the same half.
fn align_loop(q: &Quad, pcs: &mut [Pc], fwd: &[bool], ccw: bool) {
    let per = q.periods();
    let n = pcs.len();
    let ends = |pc: &Pc, f: bool| { let c = pc.curve(); let (a, z) = if f { (pc.t[0], pc.t[1]) } else { (pc.t[1], pc.t[0]) }; (c.uv(a), c.uv(z)) };
    let free = |w: [f64; 2]| q.inverse(q.s.point(w[0], w[1])).0.is_none();
    // runs: the coedge indices from one free junction to the next
    let mut runs: Vec<Vec<usize>> = vec![vec![]];
    let mut prev_end: Option<[f64; 2]> = None;
    for i in 0..n {
        let (s, e) = ends(&pcs[i], fwd[i]);
        if let Some(pe) = prev_end {
            if free(s) || free(pe) { runs.push(vec![]); } else {
                let d = [0, 1].map(|a| if per[a] > 0.0 { ((pe[a] - s[a]) / per[a]).round() * per[a] } else { 0.0 });
                if d != [0.0, 0.0] { let run = runs.last().unwrap().clone(); let _ = run; pcs[i].shift(d); }
            }
        }
        runs.last_mut().unwrap().push(i);
        prev_end = Some(ends(&pcs[i], fwd[i]).1);
        let _ = e;
    }
    if runs.len() < 2 { return; }
    // a run's shifts accumulate within it: the junctions inside were chained above by shifting each coedge to the previous
    let area = |pcs: &[Pc]| {
        let pts: Vec<[f64; 2]> = (0..n).flat_map(|i| { let c = pcs[i].curve(); let (a, z) = if fwd[i] { (pcs[i].t[0], pcs[i].t[1]) } else { (pcs[i].t[1], pcs[i].t[0]) }; (0..8).map(move |k| c.uv(a + (z - a) * k as f64 / 8.0)).collect::<Vec<_>>() }).collect();
        (0..pts.len()).map(|i| { let (p, r) = (pts[i], pts[(i + 1) % pts.len()]); p[0] * r[1] - r[0] * p[1] }).sum::<f64>()
    };
    let m = runs.len();
    let mut best: Option<(i32, Vec<i32>)> = None;
    let total = 5usize.pow((m - 1) as u32);
    for code in 0..total {
        let ks: Vec<i32> = std::iter::once(0).chain((0..m - 1).map(|j| ((code / 5usize.pow(j as u32)) % 5) as i32 - 2)).collect();
        let mut t: Vec<Pc> = pcs.iter().map(|p| Pc { kind: p.kind, p: p.p.clone(), t: p.t, fit_dev: None }).collect();
        for (r, run) in runs.iter().enumerate() { for &i in run { t[i].shift([ks[r] as f64 * per[0], 0.0]); } }
        if (area(&t) > 0.0) == ccw {
            let cost = ks.iter().map(|k| k.abs()).sum::<i32>();
            if best.as_ref().map_or(true, |b| cost < b.0) { best = Some((cost, ks)); }
        }
    }
    if let Some((_, ks)) = best { for (r, run) in runs.iter().enumerate() { for &i in run { pcs[i].shift([ks[r] as f64 * per[0], 0.0]); } } }
}

/// the p-curve of an edge on `q`, in the edge's direction
fn edge_pcurve(b: &Body, e: &Edge, q: &Quad, tol: f64, losses: &mut Losses) -> Result<Pc, String> {
    let line;
    let (t0, t1, c): (f64, f64, &dyn Crv) = match &e.curve {
        Some(c) => (e.t[0], e.t[1], c.as_ref()),
        None if e.v[0] != e.v[1] => {
            let (p, r) = (b.vertices.get(e.v[0]).p, b.vertices.get(e.v[1]).p);
            losses.add("edge without a curve written as the line between its vertices", 0.0);
            line = crate::nurbs::LineC { o: p, d: sub(r, p) };
            (0.0, 1.0, &line)
        }
        None => return Err("an edge without a curve whose ends are one vertex".into()),
    };
    let ev = |s: f64| { let (p, d, _) = c.ev(t0 + s * (t1 - t0)); (p, mulv(d, t1 - t0)) };
    Ok(pcurve(q, &ev, tol))
}

/// whether the body's surface normal and the IR surface's point opposite ways at a point of the face's boundary
fn normals_oppose(b: &Body, f: Id<Face>, q: &Quad) -> Option<bool> {
    let fc = b.faces.get(f);
    for ce in b.face_coedges(f) {
        let e = b.edges.get(ce.edge);
        let Some(c) = &e.curve else { continue };
        for k in [1, 2, 3] {
            let p = c.point(e.t[0] + (e.t[1] - e.t[0]) * k as f64 / 4.0);
            let uv = fc.surface.uv_of(p);
            let n = { let d = fc.surface.ev(uv[0], uv[1]); cross(d.u, d.v) };
            let w = q.uv_near(p, [0.0, 0.0]);
            let m = { let d = q.s.ev(w[0], w[1]); cross(d.u, d.v) };
            let s = dot(n, m);
            if s.abs() > 1e-9 * norm(n) * norm(m) { return Some(s < 0.0); }
        }
    }
    None
}
