//! `Body` to CGM IR v2 bytes (the layout `cgm::Model::read` reads), with the p-curves computed.
//!
//! Surfaces: plane, cylinder, cone, sphere and torus (kinds 1, 2, 6, 3, 4), through placements. A p-curve that is a
//! straight line in UV (kind 1) or a circle in an isotropic plane (kind 2) is written exactly; any other is a C1 cubic
//! Hermite curve (kind 3) refined until its sampled distance from the edge is within the tolerance, and that distance
//! is in the loss list. A face on any other surface, or with an edge that has neither a curve nor two vertices, is not
//! written: it goes to the IR's skipped records and the loss list names it.
use kcore::dmath::Det;
use crate::cgm::Hermite;
use crate::cgm_quad::{near, quad, Quad};
use brep::topo::window;
use brep::fit::{bisect, Losses};
use brep::geom::*;
use brep::nurbs::Crv;
use brep::topo::*;
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Options {
    /// largest distance of a fitted p-curve from its edge (model units)
    pub tol: f64,
}
impl Default for Options { fn default() -> Self { Options { tol: 1e-6 } } }

pub struct Written { pub bytes: Vec<u8>, pub losses: Losses, pub faces: usize, pub skipped: usize }

/// number of samples along an edge for the tests of its p-curve form
const SAMPLES: usize = 32;
const NODES_MAX: usize = 400;
/// worker threads for the faces' p-curves
const WORKERS: usize = 4;

/// a p-curve: IR kind, parameters, parameter range; `dev` is the largest distance from the edge when it is a fit
struct Pc { kind: u32, p: Vec<f64>, t: [f64; 2], fit_dev: Option<f64>, off: f64 }

/// the p-curve of an edge, given as `ev(s) = (point, derivative)` for s in [0, 1] (edge direction), on `q`
fn pcurve(q: &Quad, ev: &dyn Fn(f64) -> (V, V), tol: f64) -> Pc {
    let (mut pc, off) = pcurve_on(q, ev, tol);
    pc.off = off;
    pc
}

fn pcurve_on(q: &Quad, ev: &dyn Fn(f64) -> (V, V), tol: f64) -> (Pc, f64) {
    let pts: Vec<V> = (0..=SAMPLES).map(|k| ev(k as f64 / SAMPLES as f64).0).collect();
    let uv = q.track(&pts);
    let size = pts.iter().fold(1e-300f64, |m, p| m.max(norm(sub(*p, pts[0]))));
    let exact = 1e-9 * size;
    // an edge need not lie on its surface (file tolerances): the p-curve follows the nearest surface points, and how far
    // the edge is from them is reported
    let near_pts: Vec<V> = uv.iter().map(|w| q.s.point(w[0], w[1])).collect();
    let off = (0..pts.len()).map(|k| norm(sub(near_pts[k], pts[k]))).fold(0.0, f64::max);
    let off = if off > exact { off } else { 0.0 };
    // the largest distance of the surface point at the form's parameter from the nearest surface point of each sample
    let dev = |at: &dyn Fn(usize) -> [f64; 2]| (0..pts.len()).map(|k| { let w = at(k); norm(sub(q.s.point(w[0], w[1]), near_pts[k])) }).fold(0.0, f64::max);
    // a straight line in UV
    let d = [uv[SAMPLES][0] - uv[0][0], uv[SAMPLES][1] - uv[0][1]];
    let len2 = d[0] * d[0] + d[1] * d[1];
    if len2 > 0.0 {
        let frac = |w: [f64; 2]| ((w[0] - uv[0][0]) * d[0] + (w[1] - uv[0][1]) * d[1]) / len2;
        let on = |k: usize| { let f = frac(uv[k]); [uv[0][0] + f * d[0], uv[0][1] + f * d[1]] };
        // a line within the tolerance is a fit (listed unless it is exact), and far cheaper than a spline
        let dl = dev(&on);
        if dl <= tol { return (Pc { kind: 1, p: vec![uv[0][0], uv[0][1], d[0], d[1]], t: [0.0, 1.0], fit_dev: (dl > exact).then_some(dl), off: 0.0 }, off); }
    }
    if let Some(c) = plane_circle(q, &uv, exact, tol) { return (c, off); }
    (hermite(q, ev, &uv, tol), off)
}

/// a circle of the plane's UV (an isotropic plane): kind 2, `t / (r s)` the angle
fn plane_circle(q: &Quad, uv: &[[f64; 2]], exact: f64, tol: f64) -> Option<Pc> {
    let (a, b) = q.plane()?;
    if (dot(a, a) - dot(b, b)).abs() > 1e-12 * dot(a, a) || dot(a, b).abs() > 1e-12 * dot(a, a) { return None; }
    // the circle through the first, middle and last sample
    let (p, m, e) = (uv[0], uv[uv.len() / 2], uv[uv.len() - 1]);
    let (ax, ay, bx, by) = (m[0] - p[0], m[1] - p[1], e[0] - p[0], e[1] - p[1]);
    let det = 2.0 * (ax * by - ay * bx);
    if det.abs() < 1e-14 * (ax.dhypot(ay) * bx.dhypot(by)).max(1e-300) { return None; }
    let (sa, sb) = (ax * ax + ay * ay, bx * bx + by * by);
    let c = [p[0] + (by * sa - ay * sb) / det, p[1] + (ax * sb - bx * sa) / det];
    let r = (p[0] - c[0]).dhypot(p[1] - c[1]);
    // the angle grows along the samples, without jumps
    let mut ang = vec![(p[1] - c[1]).datan2(p[0] - c[0])];
    for w in &uv[1..] { let t = (w[1] - c[1]).datan2(w[0] - c[0]); ang.push(near(t, *ang.last().unwrap(), TAU)); }
    let sweep = ang[ang.len() - 1] - ang[0];
    if sweep == 0.0 { return None; }
    let monotone = ang.windows(2).all(|w| (w[1] - w[0]) * sweep >= 0.0);
    let s = sweep.signum();
    let at = |k: usize| [c[0] + r * ang[k].dcos(), c[1] + r * ang[k].dsin()];
    let off = (0..uv.len()).map(|k| { let (x, y) = (at(k), uv[k]); (x[0] - y[0]).dhypot(x[1] - y[1]) }).fold(0.0, f64::max);
    // the plane's UV is scaled by |a|: the distance in space
    let dev = off * dot(a, a).sqrt();
    (monotone && dev <= tol).then(|| Pc { kind: 2, p: vec![c[0], c[1], r, s], t: [ang[0] * r * s, ang[ang.len() - 1] * r * s], fit_dev: (dev > exact).then_some(dev), off: 0.0 })
}

/// C1 cubic Hermite p-curve over s in [0, 1] (kind 3), nodes added where the sampled distance exceeds `tol`
fn hermite(q: &Quad, ev: &dyn Fn(f64) -> (V, V), uv0: &[[f64; 2]], tol: f64) -> Pc {
    let nodes: Vec<(f64, [f64; 2])> = (0..=8).map(|k| (k as f64 / 8.0, uv0[k * SAMPLES / 8])).collect();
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
    let start: Vec<(f64, ([f64; 2], [f64; 2]))> = nodes.iter().map(|&(s, w)| (s, node(s, w))).collect();
    let (data, worst) = bisect(start, NODES_MAX, tol, |s, prev| node(s, q.uv_near(ev(s).0, prev.0)), |a, b| {
        let h = Hermite { k: vec![a.0, b.0], dim: 2, p: [(a.1).0, (b.1).0].concat(), d1: [(a.1).1, (b.1).1].concat(), d2: None };
        // distance of the curve from the edge at the quarter points of the interval
        [0.125, 0.375, 0.625, 0.875].iter().map(|&f| {
            let s = a.0 + f * (b.0 - a.0);
            let mut w = [0.0; 2];
            h.eval(s, &mut w);
            let near = q.uv_near(ev(s).0, w);
            norm(sub(q.s.point(w[0], w[1]), q.s.point(near[0], near[1])))
        }).fold(0.0, f64::max)
    });
    let n = data.len();
    let mut p = vec![n as f64];
    p.extend(data.iter().map(|d| d.0));
    p.extend(data.iter().map(|d| (d.1).0[0]));
    p.extend(data.iter().map(|d| (d.1).0[1]));
    p.extend(data.iter().map(|d| (d.1).1[0]));
    p.extend(data.iter().map(|d| (d.1).1[1]));
    p.push(0.0);
    Pc { kind: 3, p, t: [0.0, 1.0], fit_dev: Some(worst), off: 0.0 }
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
    // the window of a surface without closed form: the union over its faces
    let mut wins: HashMap<usize, [f64; 4]> = HashMap::new();
    for f in b.shell_faces() {
        let fc = b.faces.get(f);
        if let (SurfKind::Opaque, Some(w)) = (fc.surface.kind(), window(b, f)) {
            let e = wins.entry(Arc::as_ptr(&fc.surface) as *const () as usize).or_insert(w);
            *e = [e[0].min(w[0]), e[1].max(w[1]), e[2].min(w[2]), e[3].max(w[3])];
        }
    }
    // the surfaces in face order, then the faces' p-curves in parallel (each depends on its face alone), then the IR in face order
    let mut tasks: Vec<(usize, Id<Face>, Result<(usize, Arc<Quad>), String>)> = vec![];
    for (k, (_, sh)) in b.shells.iter().enumerate() {
        for &f in &sh.faces {
            let fc = b.faces.get(f);
            let key = Arc::as_ptr(&fc.surface) as *const () as usize;
            if let std::collections::hash_map::Entry::Vacant(e) = quads.entry(key) {
                let made = quad(fc.surface.as_ref(), &Rigid::ID, wins.get(&key).copied(), o.tol, &mut losses).map(|q| { ir.surfaces.push((q.kind, q.p.clone())); (ir.surfaces.len() - 1, Arc::new(q)) });
                e.insert(made);
            }
            tasks.push((k, f, quads[&key].clone()));
        }
    }
    let data = brep::par::map(tasks.len(), WORKERS, |i| match &tasks[i].2 { Ok((_, q)) => compute_face(b, tasks[i].1, q, o), Err(e) => Err(e.clone()) });
    let mut shells: Vec<(bool, Vec<(usize, i32)>)> = b.shells.iter().map(|(_, sh)| (sh.closed, vec![])).collect();
    for ((k, f, q), d) in tasks.iter().zip(data) {
        match d {
            Ok(fd) => {
                for (what, dev) in &fd.losses { losses.add(what, *dev); }
                let (fi, sense) = emit_face(b, fd, q.as_ref().unwrap().0, f.ix(), &mut ir, &mut edge_ix, &mut vert_ix);
                face_ix.insert(*f, fi);
                shells[*k].1.push((fi, sense));
            }
            Err(why) => {
                shells[*k].0 = false;
                losses.add("face not written (no IR form for its surface or edges)", 0.0);
                ir.skipped.push((f.ix(), why));
            }
        }
    }
    ir.shells = shells;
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

/// a face's coedges with their p-curves (loops of (p-curve, edge, edge runs with the loop)), its shell sense, and what
/// its p-curves cost
struct FaceData { sense: i32, loops: Vec<Vec<(Pc, Id<Edge>, bool)>>, losses: Vec<(&'static str, f64)> }

fn compute_face(b: &Body, f: Id<Face>, q: &Quad, o: &Options) -> Result<FaceData, String> {
    let fc = b.faces.get(f);
    // the body's surface normal against the IR surface's at a point of the boundary tells whether the IR surface runs the other way
    let flip = normals_oppose(b, f, q).ok_or("no boundary point with a normal")?;
    let sense = if fc.sense ^ flip { -1 } else { 1 };
    let mut losses = Losses::default();
    let mut out: Vec<Vec<(Pc, Id<Edge>, bool)>> = vec![];
    let mut outer: Vec<[f64; 2]> = vec![];
    for (k, l) in fc.loops.iter().enumerate() {
        let mut items: Vec<(Option<Pc>, Id<Edge>, bool)> = vec![];
        for &c in &b.loops.get(*l).coedges {
            let ce = b.coedges.get(c);
            items.push((edge_pcurve(b, b.edges.get(ce.edge), q, o.tol, &mut losses)?, ce.edge, ce.sense));
        }
        let fwd: Vec<bool> = items.iter().map(|i| i.2).collect();
        let mut pcs: Vec<Option<Pc>> = items.iter_mut().map(|i| i.0.take()).collect();
        let real: Vec<usize> = (0..pcs.len()).filter(|&i| pcs[i].is_some()).collect();
        let mut aligned: Vec<Pc> = real.iter().map(|&i| pcs[i].take().unwrap()).collect();
        let dirs: Vec<bool> = real.iter().map(|&i| fwd[i]).collect();
        // the outer loop runs counter-clockwise about the outward normal, which is the IR surface's when the shell sense is -1
        align_loop(q, &mut aligned, &dirs, (k == 0) == (sense == -1));
        if k == 0 { outer = polyline(&aligned, &dirs); } else { place_inside(q, &mut aligned, &dirs, &outer); }
        for (&i, pc) in real.iter().zip(aligned) { pcs[i] = Some(pc); }
        // a collapsed edge (no curve, one vertex) runs from where its predecessor ends to where its successor starts
        for i in 0..pcs.len() {
            if pcs[i].is_some() { continue; }
            let n = pcs.len();
            let (Some(p), Some(nx)) = (&pcs[(i + n - 1) % n], &pcs[(i + 1) % n]) else { return Err("two collapsed edges in a row".into()) };
            let (from, to) = (p.traverse(fwd[(i + n - 1) % n]).1, nx.traverse(fwd[(i + 1) % n]).0);
            let (a, d) = if fwd[i] { (from, to) } else { (to, from) };
            pcs[i] = Some(Pc { kind: 1, p: vec![a[0], a[1], d[0] - a[0], d[1] - a[1]], t: [0.0, 1.0], fit_dev: None, off: 0.0 });
        }
        out.push(pcs.into_iter().map(|p| p.unwrap()).zip(items).map(|(pc, (_, e, fwd))| (pc, e, fwd)).collect());
    }
    let mut list: Vec<(&'static str, f64)> = vec![];
    for l in &out { for (pc, _, _) in l {
        if let Some(d) = pc.fit_dev { list.push(("p-curve fitted within the tolerance", d)); }
        if pc.off > 0.0 { list.push(("edge off its surface: the p-curve follows the surface points nearest it", pc.off)); }
    } }
    // the edges' own notes (a line between vertices for a curveless edge)
    for (k, (n, d)) in &losses.0 { for _ in 0..*n { list.push((k, *d)); } }
    Ok(FaceData { sense, loops: out, losses: list })
}

/// the face in the IR: its edges and vertices get their numbers in the order the faces come
fn emit_face(b: &Body, fd: FaceData, si: usize, id: usize, ir: &mut Ir, edges: &mut HashMap<Id<Edge>, usize>, verts: &mut HashMap<Id<Vertex>, usize>) -> (usize, i32) {
    let mut loops = vec![];
    for l in fd.loops {
        let start = ir.coedges.len();
        for (pc, e, fwd) in l {
            let ei = match edges.get(&e) {
                Some(&i) => i,
                None => { let v = b.edges.get(e).v.map(|v| { let n = verts.len(); *verts.entry(v).or_insert(n) }); ir.edges.push(v); edges.insert(e, ir.edges.len() - 1); ir.edges.len() - 1 }
            };
            ir.pcurves.push((pc.kind, si, pc.p));
            ir.coedges.push((ir.pcurves.len() - 1, ei, if fwd { 1 } else { -1 }, pc.t[0], pc.t[1]));
        }
        loops.push((start, ir.coedges.len() - start));
    }
    let l0 = ir.loops.len();
    ir.loops.extend(loops.iter().copied());
    ir.faces.push((si, l0, loops.len(), id));
    (ir.faces.len() - 1, fd.sense)
}

impl Pc {
    fn curve(&self) -> crate::cgm::PCurve { crate::cgm::pcurve(self.kind, &self.p).expect("a p-curve this writer made") }
    /// the parameters at the start and the end of the coedge, in the loop's direction when `fwd`
    fn traverse(&self, fwd: bool) -> ([f64; 2], [f64; 2]) {
        let c = self.curve();
        let (a, z) = if fwd { (self.t[0], self.t[1]) } else { (self.t[1], self.t[0]) };
        (c.uv(a), c.uv(z))
    }
    fn shift(&mut self, d: [f64; 2]) {
        match self.kind {
            1 => { self.p[0] += d[0]; self.p[1] += d[1]; }
            3 => { let n = self.p[0] as usize; for i in 0..n { self.p[1 + n + i] += d[0]; self.p[1 + 2 * n + i] += d[1]; } }
            _ => {}
        }
    }
}

/// the loop's boundary as a UV polyline
fn polyline(pcs: &[Pc], fwd: &[bool]) -> Vec<[f64; 2]> {
    pcs.iter().zip(fwd).flat_map(|(pc, &f)| {
        let c = pc.curve();
        (0..16).map(move |k| { let s = k as f64 / 16.0; c.uv(if f { pc.t[0] + s * (pc.t[1] - pc.t[0]) } else { pc.t[1] - s * (pc.t[1] - pc.t[0]) }) })
    }).collect()
}

/// Moves an inner loop by whole periods into the outer loop: each loop is chained on its own, and its copies one period
/// apart are the same boundary, but only one of them lies inside the face.
fn place_inside(q: &Quad, pcs: &mut [Pc], fwd: &[bool], outer: &[[f64; 2]]) {
    if outer.len() < 3 || (q.per[0] <= 0.0 && q.per[1] <= 0.0) { return; }
    let at = pcs[0].traverse(fwd[0]).0;
    let inside = |w: [f64; 2]| {
        let mut c = false;
        for i in 0..outer.len() {
            let (a, b) = (outer[i], outer[(i + 1) % outer.len()]);
            if (a[1] > w[1]) != (b[1] > w[1]) && w[0] < a[0] + (w[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]) { c = !c; }
        }
        c
    };
    let r = |a: usize| if q.per[a] > 0.0 { -3i32..=3 } else { 0..=0 };
    let mut best: Option<(i32, [f64; 2])> = None;
    for i in r(0) { for j in r(1) {
        let d = [i as f64 * q.per[0], j as f64 * q.per[1]];
        if inside([at[0] + d[0], at[1] + d[1]]) {
            let m = i.abs() + j.abs();
            if best.is_none_or(|b| m < b.0) { best = Some((m, d)); }
        }
    } }
    if let Some((_, d)) = best { for pc in pcs.iter_mut() { pc.shift(d); } }
}

/// Moves the p-curves of a loop by whole periods so that they chain, as the mesher chains them: a junction at a free
/// parameter (a pole, an apex) is no step of the boundary and keeps the stored values, so the runs between such
/// junctions are placed so that the ring has the orientation `ccw` (the face lies on its left): the least movement
/// that does. Without it two faces on one sphere could both enclose the same half.
fn align_loop(q: &Quad, pcs: &mut [Pc], fwd: &[bool], ccw: bool) {
    let per = q.per;
    let n = pcs.len();
    let ends = |pc: &Pc, f: bool| pc.traverse(f);
    let free = |w: [f64; 2]| q.singular(w);
    // runs: the coedge indices from one free junction to the next
    let mut runs: Vec<Vec<usize>> = vec![vec![]];
    let mut prev_end: Option<[f64; 2]> = None;
    for i in 0..n {
        let (s, _) = ends(&pcs[i], fwd[i]);
        if let Some(pe) = prev_end {
            if free(s) || free(pe) { runs.push(vec![]); } else {
                let d = [0, 1].map(|a| if per[a] > 0.0 { ((pe[a] - s[a]) / per[a]).round() * per[a] } else { 0.0 });
                if d != [0.0, 0.0] { pcs[i].shift(d); }
            }
        }
        runs.last_mut().unwrap().push(i);
        prev_end = Some(ends(&pcs[i], fwd[i]).1);
    }
    // a loop that closes at a junction that is no pole is one run round the start: its last run ends where its first begins
    if runs.len() > 1 {
        let (pe, s) = (prev_end.unwrap(), ends(&pcs[0], fwd[0]).0);
        if !(free(pe) || free(s)) {
            let d = [0, 1].map(|a| if per[a] > 0.0 { ((s[a] - pe[a]) / per[a]).round() * per[a] } else { 0.0 });
            let last = runs.pop().unwrap();
            for &i in &last { pcs[i].shift(d); }
            runs[0].splice(0..0, last);
        }
    }
    if runs.len() < 2 { return; }
    // The ring's signed area is linear in the runs' shifts (a shoelace sum with the y values fixed), so each run's
    // effect is one measured slope; runs are then moved one period at a time, the steepest gain first, until the
    // orientation is right (at most 2 periods each way, so at most 4 per run).
    let area = |pcs: &[Pc]| {
        let pts: Vec<[f64; 2]> = (0..n).flat_map(|i| { let c = pcs[i].curve(); let (t0, t1) = if fwd[i] { (pcs[i].t[0], pcs[i].t[1]) } else { (pcs[i].t[1], pcs[i].t[0]) }; (0..8).map(move |k| c.uv(t0 + (t1 - t0) * k as f64 / 8.0)).collect::<Vec<_>>() }).collect();
        (0..pts.len()).map(|i| { let (p, r) = (pts[i], pts[(i + 1) % pts.len()]); p[0] * r[1] - r[0] * p[1] }).sum::<f64>()
    };
    // runs move along the first periodic parameter
    let a = if per[0] > 0.0 { 0 } else { 1 };
    let axis = |k: i32| { let mut d = [0.0; 2]; d[a] = k as f64 * per[a]; d };
    let sign = if ccw { 1.0 } else { -1.0 };
    let a0 = sign * area(pcs);
    let slope: Vec<f64> = runs.iter().map(|run| {
        let mut t: Vec<Pc> = pcs.iter().map(|p| Pc { kind: p.kind, p: p.p.clone(), t: p.t, fit_dev: None, off: 0.0 }).collect();
        for &i in run { t[i].shift(axis(1)); }
        sign * area(&t) - a0
    }).collect();
    let (mut f, mut ks) = (a0, vec![0i32; runs.len()]);
    for _ in 0..4 * runs.len() {
        if f > 0.0 { break; }
        // the first run stays; the others move where that gains most
        let Some((r, d, g)) = (1..runs.len()).flat_map(|r| [-1, 1].map(|d| (r, d, d as f64 * slope[r]))).filter(|&(r, d, g)| g > 0.0 && (ks[r] + d).abs() <= 2).max_by(|x, y| x.2.total_cmp(&y.2)) else { break };
        ks[r] += d;
        f += g;
    }
    for (r, run) in runs.iter().enumerate() { for &i in run { pcs[i].shift(axis(ks[r])); } }
}

/// the p-curve of an edge on `q`, in the edge's direction
fn edge_pcurve(b: &Body, e: &Edge, q: &Quad, tol: f64, losses: &mut Losses) -> Result<Option<Pc>, String> {
    let line;
    let (t0, t1, c): (f64, f64, &dyn Crv) = match &e.curve {
        Some(c) => (e.t[0], e.t[1], c.as_ref()),
        None if e.v[0] != e.v[1] => {
            let (p, r) = (b.vertices.get(e.v[0]).p, b.vertices.get(e.v[1]).p);
            losses.add("edge without a curve written as the line between its vertices", 0.0);
            line = brep::nurbs::LineC { o: p, d: sub(r, p) };
            (0.0, 1.0, &line)
        }
        None => return Ok(None),
    };
    let ev = |s: f64| { let (p, d, _) = c.ev(t0 + s * (t1 - t0)); (p, mulv(d, t1 - t0)) };
    Ok(Some(pcurve(q, &ev, tol)))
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
            let w = q.uv_first(p);
            let m = { let d = q.s.ev(w[0], w[1]); cross(d.u, d.v) };
            let s = dot(n, m);
            if s.abs() > 1e-9 * norm(n) * norm(m) { return Some(s < 0.0); }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a loop that goes from pole to pole and back many times is placed run by run, not by trying every combination
    /// of shifts (5^(runs-1))
    #[test]
    fn a_loop_touching_the_poles_many_times_is_aligned_in_linear_work() {
        let hp = std::f64::consts::FRAC_PI_2;
        let mut losses = Losses::default();
        let q = quad(&brep::geom::Sphere { r: 1.0 }, &Rigid::ID, None, 1e-6, &mut losses).unwrap();
        let line = |u: f64, up: bool| Pc { kind: 1, p: if up { vec![u, -hp, 0.0, 2.0 * hp] } else { vec![u, hp, 0.0, -2.0 * hp] }, t: [0.0, 1.0], fit_dev: None, off: 0.0 };
        let m = 120;
        let mut pcs: Vec<Pc> = (0..m).map(|i| line(i as f64 * 0.05, i % 2 == 0)).collect();
        let t = brep::clock::Instant::now();
        align_loop(&q, &mut pcs, &vec![true; m], true);
        assert!(t.elapsed().as_secs_f64() < 5.0);
        // every run moved by at most two periods
        let per = q.per[0];
        assert!(pcs.iter().enumerate().all(|(i, p)| (p.p[0] - i as f64 * 0.05).abs() <= 2.0 * per + 1e-9));
    }
}
