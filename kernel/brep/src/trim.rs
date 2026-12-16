//! Faces in parameter space. A face's loops become UV polylines in a normalized frame `uv' = (±u, v)` where
//! the sign makes the face's outer loops counter-clockwise (face normal = surface normal when `sense`).
//! Periodic directions are unwrapped continuously along each loop; points are tested on every periodic sheet.
use kcore::dmath::Det;
use crate::exact::orient2d;
use crate::geom::*;
use crate::nurbs::{tess, Crv};
use crate::topo::*;
use std::sync::OnceLock;

/// chordal tolerance of edge tessellation (model units)
pub const SAG: f64 = 1e-5;
/// chordal tolerance of the topology steps (boundary events, arrangement, classification) relative to an edge's
/// extent: they decide which side of which curve a point is on, never a distance, so they need no finer sampling
/// (the geometry stays exact on the edge curves); shorter chords than `SAG` are never needed
pub const TOPO_REL: f64 = 1e-3;
/// `TOPO_REL` of the extent of the curve over [t0, t1] (box diagonal of 9 samples), at least `SAG`
pub fn topo_sag(c: &dyn Crv, t0: f64, t1: f64) -> f64 {
    let mut bb = [f64::MAX, f64::MIN, f64::MAX, f64::MIN, f64::MAX, f64::MIN];
    for i in 0..9 { let p = c.point(t0 + (t1 - t0) * i as f64 / 8.0); for k in 0..3 { bb[2 * k] = bb[2 * k].min(p[k]); bb[2 * k + 1] = bb[2 * k + 1].max(p[k]); } }
    (TOPO_REL * ((bb[1] - bb[0]).dhypot(bb[3] - bb[2]).dhypot(bb[5] - bb[4]))).max(SAG)
}

pub type P2 = [f64; 2];

/// one edge use in UV: polyline in traversal direction, with curve parameters and end vertices
#[derive(Clone)]
pub struct Item { pub e: Id<Edge>, pub sense: bool, pub uv: Vec<P2>, pub p: Vec<V>, pub t: Vec<f64>, pub v: [Id<Vertex>; 2] }

#[derive(Clone)]
pub struct Trim {
    /// +1 or -1: u is mirrored for faces whose normal opposes the surface normal
    pub sg: f64,
    /// periods of u and v (0 = not periodic)
    pub per: [f64; 2],
    pub loops: Vec<Vec<Item>>,
    poly: Vec<Vec<P2>>,
    pub bb: [f64; 4],
    /// largest chordal tolerance of the edge samplings, and the largest UV length per unit of 3D length of a sampled segment
    pub sag: f64,
    pub uv_scale: f64,
    /// segments of `poly` (polygon, index) and of the loop items (flat item number, index), binned by box
    /// built on first use (most faces are never queried): the polygon segments, and the loop-item segments with the
    /// (loop, item) of each flat item number
    ix: Vec<LoopIx>,
}
/// per-loop index: boxes of its polygon and of its item polylines, and their segment grids built on first use, so a
/// query touches only the loops whose box is relevant (a face with many holes queried near one of them)
#[derive(Clone, Default)]
struct LoopIx { pbb: [f64; 4], ibb: [f64; 4], poly: OnceLock<Grid>, items: OnceLock<Grid> }
fn box_of<'a>(pts: impl Iterator<Item = &'a P2>) -> [f64; 4] { pts.fold([f64::MAX, f64::MIN, f64::MAX, f64::MIN], |b, q| [b[0].min(q[0]), b[1].max(q[0]), b[2].min(q[1]), b[3].max(q[1])]) }
fn overlap(a: [f64; 4], b: [f64; 4]) -> bool { a[0] <= b[1] && b[0] <= a[1] && a[2] <= b[3] && b[2] <= a[3] }

/// Uniform grid over a box; each segment is listed in every cell its bounding box overlaps (CSR layout).
#[derive(Default, Clone)]
struct Grid { o: P2, h: P2, n: [usize; 2], start: Vec<u32>, segs: Vec<[u32; 2]> }
impl Grid {
    fn cell(&self, k: usize, x: f64) -> usize { (((x - self.o[k]) / self.h[k]).floor().max(0.0) as usize).min(self.n[k] - 1) }
    /// segments `(a, b, id)`; about one segment per cell
    fn new(bb: [f64; 4], segs: impl Iterator<Item = (P2, P2, [u32; 2])> + Clone) -> Grid {
        let m = segs.clone().count().max(1);
        let (w, hh) = ((bb[1] - bb[0]).max(1e-300), (bb[3] - bb[2]).max(1e-300));
        let side = (m as f64).sqrt().ceil() as usize;
        let n = [side.clamp(1, 1024), side.clamp(1, 1024)];
        let mut g = Grid { o: [bb[0], bb[2]], h: [w / n[0] as f64, hh / n[1] as f64], n, start: vec![0; n[0] * n[1] + 1], segs: vec![] };
        let span = |g: &Grid, a: P2, b: P2| ([g.cell(0, a[0].min(b[0])), g.cell(0, a[0].max(b[0]))], [g.cell(1, a[1].min(b[1])), g.cell(1, a[1].max(b[1]))]);
        for (a, b, _) in segs.clone() { let (x, y) = span(&g, a, b); for j in y[0]..=y[1] { for i in x[0]..=x[1] { g.start[j * n[0] + i + 1] += 1; } } }
        for c in 0..n[0] * n[1] { g.start[c + 1] += g.start[c]; }
        let mut fill = g.start.clone();
        g.segs = vec![[0; 2]; g.start[n[0] * n[1]] as usize];
        for (a, b, id) in segs { let (x, y) = span(&g, a, b); for j in y[0]..=y[1] { for i in x[0]..=x[1] { let c = j * n[0] + i; g.segs[fill[c] as usize] = id; fill[c] += 1; } } }
        g
    }
    fn at(&self, i: usize, j: usize) -> &[[u32; 2]] { let c = j * self.n[0] + i; &self.segs[self.start[c] as usize..self.start[c + 1] as usize] }
    /// `f` on the segments of the cells overlapping box `bb` (a segment spanning several cells repeats)
    fn each(&self, bb: [f64; 4], mut f: impl FnMut([u32; 2])) {
        for j in self.cell(1, bb[2])..=self.cell(1, bb[3]) { for i in self.cell(0, bb[0])..=self.cell(0, bb[1]) { for &x in self.at(i, j) { f(x); } } }
    }
}

pub fn area(poly: &[P2]) -> f64 { (0..poly.len()).map(|i| { let (p, q) = (poly[i], poly[(i + 1) % poly.len()]); p[0] * q[1] - p[1] * q[0] }).sum::<f64>() / 2.0 }
fn o2(a: P2, b: P2, c: P2) -> i8 { orient2d(a, b, c).0 }
/// even-odd point in polygon
pub fn in_poly(p: P2, poly: &[P2]) -> bool {
    let mut c = false;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]) { c = !c; }
    }
    c
}
pub fn pt_seg(p: P2, a: P2, b: P2) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    ((a[0] + t * dx - p[0]).powi(2) + (a[1] + t * dy - p[1]).powi(2)).sqrt()
}
/// crossing or touching of segments ab and cd (exact signs; collinear overlaps excluded): parameters along ab and cd
pub fn seg_cross(a: P2, b: P2, c: P2, d: P2) -> Option<(f64, f64)> {
    let (d1, d2, d3, d4) = (o2(c, d, a), o2(c, d, b), o2(a, b, c), o2(a, b, d));
    if d1 * d2 > 0 || d3 * d4 > 0 || (d1 == 0 && d2 == 0) { return None; }
    let den = (b[0] - a[0]) * (d[1] - c[1]) - (b[1] - a[1]) * (d[0] - c[0]);
    if den == 0.0 { return None; }
    let s = ((c[0] - a[0]) * (d[1] - c[1]) - (c[1] - a[1]) * (d[0] - c[0])) / den;
    let t = ((c[0] - a[0]) * (b[1] - a[1]) - (c[1] - a[1]) * (b[0] - a[0])) / den;
    Some((s.clamp(0.0, 1.0), t.clamp(0.0, 1.0)))
}
pub fn seg_dist(a: P2, b: P2, c: P2, d: P2) -> f64 {
    if seg_cross(a, b, c, d).is_some() { return 0.0; }
    pt_seg(a, c, d).min(pt_seg(b, c, d)).min(pt_seg(c, a, b)).min(pt_seg(d, a, b))
}

/// the parameter directions without a period whose two range ends are the same curve (a seam); sampled at three places
fn closed_dirs(s: &dyn Surf) -> [bool; 2] {
    let d = s.dom();
    let size = norm(sub(s.point(d[0], d[2]), s.point(0.5 * (d[0] + d[1]), 0.5 * (d[2] + d[3]))));
    let per = [s.per_u(), s.per_v()];
    [0, 1].map(|k| !per[k] && [0.25, 0.5, 0.75].iter().all(|f| {
        let w = d[2 - 2 * k] + f * (d[3 - 2 * k] - d[2 - 2 * k]);
        let at = |x: f64| if k == 0 { s.point(x, w) } else { s.point(w, x) };
        norm(sub(at(d[2 * k]), at(d[2 * k + 1]))) <= 1e-6 * size
    }))
}

/// a closed surface without a period (a spline whose range ends meet in a seam) seen as periodic across the seam: its
/// loops then wrap and unwrap as on a cylinder. It evaluates at the parameter reduced into the range. Where the other
/// parameter has a degenerate end (all of it one point: the tip of a cone), that end is a pole, which the meshing
/// knows only at the ends of v: a surface closed in v with such an end in u is seen with u and v exchanged (its
/// normal then points the other way: `flipped`).
pub struct Seam<'a> { s: &'a dyn Surf, per: [f64; 2], swap: bool, poles: [bool; 2] }
impl<'a> Seam<'a> {
    pub fn of(s: &'a dyn Surf) -> Option<Seam<'a>> {
        let (c, d) = (closed_dirs(s), s.dom());
        if !c[0] && !c[1] { return None; }
        let size = norm(sub(s.point(d[0], d[2]), s.point(0.5 * (d[0] + d[1]), 0.5 * (d[2] + d[3]))));
        // the end of the range of direction k at which the other parameter changes nothing
        let degenerate = |k: usize, hi: bool| {
            let at = d[2 * k + hi as usize];
            let pt = |f: f64| { let w = d[2 - 2 * k] + f * (d[3 - 2 * k] - d[2 - 2 * k]); if k == 0 { s.point(at, w) } else { s.point(w, at) } };
            let p0 = pt(0.0);
            [0.2, 0.4, 0.6, 0.8, 1.0].iter().all(|&f| norm(sub(pt(f), p0)) <= 1e-6 * size)
        };
        // a surface periodic in one direction and closed in the other (a revolution of a circle) is left to the sheet
        // choice of its own parametrization: its two covers of one point (a profile circle centred on the axis) tie
        if s.per_u() || s.per_v() { return None; }
        let per = [if c[0] { d[1] - d[0] } else { 0.0 }, if c[1] { d[3] - d[2] } else { 0.0 }];
        if c[0] { return Some(Seam { s, per, swap: false, poles: if c[1] { [false; 2] } else { [degenerate(1, false), degenerate(1, true)] } }); }
        let (lo, hi) = (degenerate(0, false), degenerate(0, true));
        if lo || hi { return Some(Seam { s, per: [per[1], 0.0], swap: true, poles: [lo, hi] }); }
        Some(Seam { s, per, swap: false, poles: [false; 2] })
    }
    /// the normal of this view is the reverse of the surface's
    pub fn flipped(&self) -> bool { self.swap }
    fn red(&self, u: f64, v: f64) -> (f64, f64) {
        let (u, v) = if self.swap { (v, u) } else { (u, v) };
        let d = self.s.dom();
        let per = if self.swap { [0.0, self.per[0]] } else { self.per };
        let r = |x: f64, k: usize| if per[k] > 0.0 && (x < d[2 * k] || x > d[2 * k + 1]) { d[2 * k] + (x - d[2 * k]).rem_euclid(per[k]) } else { x };
        (r(u, 0), r(v, 1))
    }
    fn exch(&self, d: D2) -> D2 { if self.swap { D2 { p: d.p, u: d.v, v: d.u, uu: d.vv, uv: d.uv, vv: d.uu } } else { d } }
}
impl Surf for Seam<'_> {
    fn ev(&self, u: f64, v: f64) -> D2 { let (u, v) = self.red(u, v); self.exch(self.s.ev(u, v)) }
    fn ev1(&self, u: f64, v: f64) -> D2 { let (u, v) = self.red(u, v); self.exch(self.s.ev1(u, v)) }
    fn point(&self, u: f64, v: f64) -> V { let (u, v) = self.red(u, v); self.s.point(u, v) }
    fn dom(&self) -> [f64; 4] { let d = self.s.dom(); if self.swap { [d[2], d[3], d[0], d[1]] } else { d } }
    fn per_u(&self) -> bool { self.per[0] > 0.0 }
    fn per_v(&self) -> bool { self.per[1] > 0.0 }
    fn periods(&self) -> [f64; 2] { self.per }
    fn poles(&self) -> [bool; 2] { self.poles }
    fn implicit(&self, p: V) -> Option<f64> { self.s.implicit(p) }
    fn uv_of(&self, p: V) -> [f64; 2] { let q = self.s.uv_of(p); if self.swap { [q[1], q[0]] } else { q } }
    fn cells(&self) -> [usize; 2] { let c = self.s.cells(); if self.swap { [c[1], c[0]] } else { c } }
    fn kind(&self) -> SurfKind<'_> { self.s.kind() }
}

impl Trim {
    pub fn new(b: &Body, s: &dyn Surf, sense: bool, loops: &[Vec<(Id<Edge>, bool)>]) -> Trim { Self::with_sag(b, s, sense, loops, SAG) }
    /// edges sampled at the topology tolerance (`topo_sag`)
    /// this trim for another face with the same geometry (same surface, senses, curves, parameters and vertex
    /// positions, loop by loop): only the edge and vertex ids change, taken from `loops` in `b`
    pub fn relabel(mut self, b: &Body, loops: &[Vec<(Id<Edge>, bool)>]) -> Trim {
        for (items, l) in self.loops.iter_mut().zip(loops) {
            for (it, &(e, sense)) in items.iter_mut().zip(l) { let v = b.edges.get(e).v; it.e = e; it.v = if sense { v } else { [v[1], v[0]] }; }
        }
        self
    }
    /// the sampling tolerance of `topo` for an edge of `b`
    pub fn topo_sag_of(b: &Body) -> impl Fn(Id<Edge>) -> f64 + '_ { move |e| { let ed = b.edges.get(e); ed.curve.as_deref().map_or(SAG, |c| topo_sag(c, ed.t[0], ed.t[1])) } }
    pub fn topo(b: &Body, s: &dyn Surf, sense: bool, loops: &[Vec<(Id<Edge>, bool)>]) -> Trim {
        Self::with_edge_sag(b, s, sense, loops, &Self::topo_sag_of(b))
    }
    /// edges tessellated to chordal tolerance `sag`
    pub fn with_sag(b: &Body, s: &dyn Surf, sense: bool, loops: &[Vec<(Id<Edge>, bool)>], sag: f64) -> Trim { Self::with_edge_sag(b, s, sense, loops, &|_| sag) }
    /// each edge tessellated to its own chordal tolerance (shared edges get the same value in every face)
    pub fn with_edge_sag(b: &Body, s: &dyn Surf, sense: bool, loops: &[Vec<(Id<Edge>, bool)>], sag: &dyn Fn(Id<Edge>) -> f64) -> Trim {
        Self::assemble(s, sense, loops.iter().map(|l| Self::loop_items(b, s, sense, l, sag)).collect())
    }
    fn header(s: &dyn Surf, sense: bool) -> Trim {
        let d = s.dom();
        let per = [if s.per_u() { d[1] - d[0] } else { 0.0 }, if s.per_v() { d[3] - d[2] } else { 0.0 }];
        Trim { sg: if sense { 1.0 } else { -1.0 }, per, loops: vec![], poly: vec![], bb: [f64::MAX, f64::MIN, f64::MAX, f64::MIN], sag: 0.0, uv_scale: 0.0, ix: vec![] }
    }
    /// one loop's edge uses in UV, sampled to `sag` (each loop is independent of the others), and the largest sag used
    pub fn loop_items(b: &Body, s: &dyn Surf, sense: bool, l: &[(Id<Edge>, bool)], sag: &dyn Fn(Id<Edge>) -> f64) -> (Vec<Item>, f64) {
        let mut t = Self::header(s, sense);
        let d = s.dom();
        let mut items: Vec<Item> = vec![];
        let mut prev: Option<P2> = None;
        for &(e, sense) in l {
            let ed = b.edges.get(e);
            t.sag = t.sag.max(sag(e));
            let v = if sense { ed.v } else { [ed.v[1], ed.v[0]] };
            let (mut ts, mut p) = match &ed.curve {
                Some(c) => { let ts = tess(c.as_ref(), ed.t[0], ed.t[1], sag(e)); let p = ts.iter().map(|&x| c.point(x)).collect(); (ts, p) }
                None => (vec![ed.t[0], ed.t[1]], vec![b.vertices.get(ed.v[0]).p, b.vertices.get(ed.v[1]).p]),
            };
            if !sense { ts.reverse(); p.reverse(); }
            let n = p.len();
            p[0] = b.vertices.get(v[0]).p;
            p[n - 1] = b.vertices.get(v[1]).p;
            // the first point is the previous edge's last point (the same vertex): identical parameters
            let first = prev;
            let walk_tol = sag(e).min(1e-4);
            // the loop's first point may lie on a seam of a closed surface that is not periodic (the same point at both
            // ends of its range): then it takes the end its neighbour on this edge is next to
            if prev.is_none() && p.len() > 1 && closed_dirs(s).iter().any(|&c| c) {
                let w1 = t.unwrap(None, t.uv_near_tol(s, p[1], None, walk_tol));
                let (g, n) = (t.unwrap(None, t.uv_near_tol(s, p[0], None, walk_tol)), t.unwrap(Some(w1), t.uv_near_tol(s, p[0], Some(w1), walk_tol)));
                if (0..2).any(|k| t.per[k] == 0.0 && (g[k] - n[k]).abs() > 0.5 * (d[2 * k + 1] - d[2 * k])) { prev = Some(w1); }
            }
            let mut uv: Vec<P2> = p.iter().map(|&q| { let w = t.unwrap(prev, t.uv_near_tol(s, q, prev, walk_tol)); prev = Some(w); w }).collect();
            // a pole has no u of its own: it takes the u of its neighbour along this edge, and the loop runs along
            // the pole line from the previous edge's u to this one
            let pl = s.poles();
            let pole = |q: P2| (pl[0] && (q[1] - d[2]).abs() < 1e-9) || (pl[1] && (q[1] - d[3]).abs() < 1e-9);
            let n = uv.len();
            if n > 1 {
                if pole(uv[0]) { uv[0][0] = uv[1][0]; }
                if pole(uv[n - 1]) { uv[n - 1][0] = uv[n - 2][0]; prev = Some(uv[n - 1]); }
            }
            if let Some(f) = first { if !pole(uv[0]) { uv[0] = f; } }
            items.push(Item { e, sense, uv, p, t: ts, v });
        }
        // closing vertex: the loop ends where it started (unless it wraps a period, e.g. around a cylinder)
        if let (Some(f), Some(l)) = (items.first().map(|i| i.uv[0]), items.last_mut()) {
            let e = l.uv.last_mut().unwrap();
            if (e[0] - f[0]).abs() + (e[1] - f[1]).abs() < 1e-9 * (1.0 + f[0].abs() + f[1].abs()) { *e = f; }
        }
        (items, t.sag)
    }
    /// the trim of a face from its loops' items (`loop_items`): pole crossings, sheet alignment, polygons, box
    pub fn assemble(s: &dyn Surf, sense: bool, loops: Vec<(Vec<Item>, f64)>) -> Trim {
        let mut t = Self::header(s, sense);
        let per = t.per;
        for (items, sg) in loops { t.sag = t.sag.max(sg); t.loops.push(items); }
        // the outer loop (the largest) when it crosses a pole line: the crossing to the far side (u +- half a period) is
        // a tie; the side after the crossing is the one that closes the loop, else the one that orients it
        // counter-clockwise (the face on its left)
        if per[0] > 0.0 {
            let rings: Vec<f64> = t.loops.iter().map(|l| area(&Self::ring(l)).abs()).collect();
            if let Some(r) = (0..rings.len()).max_by(|&i, &j| rings[i].total_cmp(&rings[j])) {
                let l = &mut t.loops[r];
                // a cap cut along a meridian that is used in both directions has no jump at the pole (the loop returns
                // along the same meridian) and ends a period away from where it began: the pole line takes up that period
                let (pl, d) = (s.poles(), s.dom());
                let on_pole = |q: P2| (pl[0] && (q[1] - d[2]).abs() < 1e-9) || (pl[1] && (q[1] - d[3]).abs() < 1e-9);
                let n = l.len();
                let drift = l[n - 1].uv.last().unwrap()[0] - l[0].uv[0][0];
                let k = (drift / per[0]).round();
                let touch = (0..n - 1).find(|&i| on_pole(*l[i].uv.last().unwrap()) && on_pole(l[i + 1].uv[0]));
                if let (Some(j), true) = (touch, k != 0.0 && (drift - k * per[0]).abs() < 1e-6 * per[0]) {
                    for it in l[j + 1..].iter_mut() { for q in it.uv.iter_mut() { q[0] -= k * per[0]; } }
                } else if let Some(j) = (0..l.len()).find(|&i| l[i].uv[l[i].uv.len() - 1] != l[(i + 1) % l.len()].uv[0]) {
                    // a lift that comes back a whole period off its start has taken the wrong side at the pole line (the
                    // jump along it is free, so it absorbs any winding)
                    if j + 1 < l.len() && !Self::close_at_pole(l, j, per[0]) && area(&Self::ring(l)) < 0.0 {
                        for sh in [-per[0], per[0]] {
                            for it in l[j + 1..].iter_mut() { for q in it.uv.iter_mut() { q[0] += sh; } }
                            if area(&Self::ring(l)) > 0.0 { break; }
                            for it in l[j + 1..].iter_mut() { for q in it.uv.iter_mut() { q[0] -= sh; } }
                        }
                    }
                }
            }
        }
        // a loop that runs through a pole inside an item (a great circle through a sphere's poles: no item ends there) jumps half a
        // period in u between two samples; which way it jumps is free, and a loop taking the way that leaves the face on its
        // right is clockwise: the jump goes the other way (the points after it a period on) so the face lies inside
        if per[0] > 0.0 && s.poles().iter().any(|&x| x) {
            let rings: Vec<f64> = t.loops.iter().map(|l| area(&Self::ring(l)).abs()).collect();
            if let Some(r) = (0..rings.len()).max_by(|&i, &j| rings[i].total_cmp(&rings[j])) {
                let l = &mut t.loops[r];
                if area(&Self::ring(l)) < 0.0 {
                    let mut jumps: Vec<(usize, usize)> = vec![];
                    for (i, it) in l.iter().enumerate() { for j in 0..it.uv.len().saturating_sub(1) { if (it.uv[j + 1][0] - it.uv[j][0]).abs() > 0.25 * per[0] { jumps.push((i, j)); } } }
                    'search: for (i, j) in jumps {
                        for sh in [per[0], -per[0]] {
                            let mv = |l: &mut Vec<Item>, d: f64| { for q in l[i].uv[j + 1..].iter_mut() { q[0] += d; } for it in l[i + 1..].iter_mut() { for q in it.uv.iter_mut() { q[0] += d; } } };
                            mv(l, sh);
                            if area(&Self::ring(l)) > 0.0 { break 'search; }
                            mv(l, -sh);
                        }
                    }
                }
            }
        }
        Self::finish(t)
    }
    /// moves the items after the pole jump `j` of a loop by the whole periods its lift is off its start: true if it was
    fn close_at_pole(l: &mut [Item], j: usize, per: f64) -> bool {
        let (e, f) = (l[l.len() - 1].uv[l[l.len() - 1].uv.len() - 1], l[0].uv[0]);
        let k = ((f[0] - e[0]) / per).round();
        if k == 0.0 || (f[0] - e[0] - k * per).abs() > 1e-9 * per || (f[1] - e[1]).abs() > 1e-9 { return false; }
        for it in l[j + 1..].iter_mut() { for q in it.uv.iter_mut() { q[0] += k * per; } }
        true
    }
    /// sheet alignment of the loops, polygons, box and index of a trim whose loops are in place
    fn finish(mut t: Trim) -> Trim {
        let per = t.per;
        // loops on periodic surfaces: shift every loop to the sheet of the largest one
        t.poly = t.loops.iter().map(|l| Self::ring(l)).collect();
        if let Some(r) = (0..t.poly.len()).max_by(|&i, &j| area(&t.poly[i]).abs().total_cmp(&area(&t.poly[j]).abs())) {
            let c0 = centroid(&t.poly[r]);
            for i in 0..t.loops.len() {
                let c = centroid(&t.poly[i]);
                let sh = [0, 1].map(|k| if per[k] > 0.0 { -((c[k] - c0[k]) / per[k]).round() * per[k] } else { 0.0 });
                if sh != [0.0, 0.0] { for it in t.loops[i].iter_mut() { for q in it.uv.iter_mut() { q[0] += sh[0]; q[1] += sh[1]; } } }
            }
        }
        t.poly = t.loops.iter().map(|l| Self::ring(l)).collect();
        for it in t.loops.iter().flatten() { for (w, q) in it.uv.windows(2).zip(it.p.windows(2)) { let l = norm(sub(q[1], q[0])); if l > 0.0 { t.uv_scale = t.uv_scale.max((w[1][0] - w[0][0]).dhypot(w[1][1] - w[0][1]) / l); } } }
        for q in t.poly.iter().flatten() { t.bb = [t.bb[0].min(q[0]), t.bb[1].max(q[0]), t.bb[2].min(q[1]), t.bb[3].max(q[1])]; }
        t.ix = t.poly.iter().zip(&t.loops).map(|(p, l)| LoopIx { pbb: box_of(p.iter()), ibb: box_of(l.iter().flat_map(|it| it.uv.iter())), ..Default::default() }).collect();
        t
    }
    fn poly_grid(&self, k: usize) -> &Grid {
        let p = &self.poly[k];
        self.ix[k].poly.get_or_init(|| Grid::new(self.ix[k].pbb, (0..p.len()).map(|i| (p[i], p[(i + 1) % p.len()], [0, i as u32]))))
    }
    fn item_grid(&self, k: usize) -> &Grid {
        let l = &self.loops[k];
        self.ix[k].items.get_or_init(|| Grid::new(self.ix[k].ibb, l.iter().enumerate().flat_map(|(i, it)| it.uv.windows(2).enumerate().map(move |(j, w)| (w[0], w[1], [i as u32, j as u32])))))
    }
    /// `f(item, j)` on the loop-item segments (item `uv[j]..uv[j + 1]`) whose boxes may overlap `bb`; a segment may repeat
    pub fn each_segment_near<'a>(&'a self, bb: [f64; 4], mut f: impl FnMut(&'a Item, usize)) {
        for k in (0..self.loops.len()).filter(|&k| overlap(self.ix[k].ibb, bb)) {
            self.item_grid(k).each(bb, |[i, j]| f(&self.loops[k][i as usize], j as usize));
        }
    }
    /// the loop polygon: each item's points without its last one, unless the next item starts elsewhere (a pole line)
    fn ring(l: &[Item]) -> Vec<P2> {
        (0..l.len()).flat_map(|i| { let it = &l[i]; let keep = it.uv[it.uv.len() - 1] != l[(i + 1) % l.len()].uv[0]; it.uv[..it.uv.len() - (!keep) as usize].iter().copied().collect::<Vec<_>>() }).collect()
    }
    /// normalized parameters of a point (base sheet)
    pub fn uv(&self, s: &dyn Surf, p: V) -> P2 { let q = s.uv_of(p); [self.sg * q[0], q[1]] }
    /// normalized parameters of a point next to a known one (curve walking; see `uv_from`)
    pub fn uv_near(&self, s: &dyn Surf, p: V, prev: Option<P2>) -> P2 { self.uv_near_tol(s, p, prev, 1e-4) }
    /// as `uv_near`, accepting the walked parameters only when they map within `tol` of `p` (a wider tolerance than the
    /// edge's sag accepts a wrong branch: near a pole the walk can stop on the pole itself)
    pub fn uv_near_tol(&self, s: &dyn Surf, p: V, prev: Option<P2>, tol: f64) -> P2 {
        let q = uv_from(s, p, prev.map(|g| self.raw(g)), tol);
        [self.sg * q[0], q[1]]
    }
    /// raw surface parameters of a normalized point
    pub fn raw(&self, q: P2) -> P2 { [self.sg * q[0], q[1]] }
    /// q moved by whole periods next to `prev`
    pub fn unwrap(&self, prev: Option<P2>, mut q: P2) -> P2 {
        if let Some(l) = prev { for k in 0..2 { if self.per[k] > 0.0 { q[k] -= ((q[k] - l[k]) / self.per[k]).round() * self.per[k]; } } }
        q
    }
    /// sheet offsets to try for a base-sheet point
    pub fn shifts(&self) -> Vec<P2> {
        let r = |k: usize| if self.per[k] > 0.0 { vec![-self.per[k], 0.0, self.per[k], 2.0 * self.per[k], -2.0 * self.per[k]] } else { vec![0.0] };
        r(0).into_iter().flat_map(|a| r(1).into_iter().map(move |b| [a, b])).collect()
    }
    /// even-odd rule over all loops (as `in_poly`): crossings of the ray from q towards +u, counted per loop whose box
    /// the ray meets, in q's row of that loop's grid; a segment spanning several cells counts in its first cell at or
    /// right of q's
    fn inside_here(&self, q: P2) -> bool {
        if !(q[0] >= self.bb[0] && q[0] <= self.bb[1] && q[1] >= self.bb[2] && q[1] <= self.bb[3]) { return false; }
        let mut odd = false;
        for k in 0..self.poly.len() {
            let b = self.ix[k].pbb;
            if q[1] < b[2] || q[1] > b[3] || q[0] > b[1] { continue; }
            let (g, p) = (self.poly_grid(k), &self.poly[k]);
            let (c0, row) = (g.cell(0, q[0]), g.cell(1, q[1]));
            for i in c0..g.n[0] {
                for &[_, s] in g.at(i, row) {
                    let (a, b) = (p[s as usize], p[(s as usize + 1) % p.len()]);
                    if g.cell(0, a[0].min(b[0])).max(c0) != i { continue; }
                    if (a[1] > q[1]) != (b[1] > q[1]) && q[0] < a[0] + (q[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]) { odd = !odd; }
                }
            }
        }
        odd
    }
    /// distance from q (this sheet) to the boundary: loops nearest by box first; in each, cells searched in growing
    /// rings until no unvisited cell can be nearer
    fn dist_here(&self, q: P2, best: f64) -> f64 {
        let gap = |b: [f64; 4]| { let g = |lo: f64, hi: f64, x: f64| x - hi.min(x).max(lo); g(b[0], b[1], q[0]).dhypot(g(b[2], b[3], q[1])) };
        let mut order: Vec<(f64, usize)> = (0..self.poly.len()).map(|k| (gap(self.ix[k].pbb), k)).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut best = best;
        for (d, k) in order {
            if d >= best { break; }
            let (g, p) = (self.poly_grid(k), &self.poly[k]);
            let (ci, cj) = (g.cell(0, q[0]) as i64, g.cell(1, q[1]) as i64);
            let g0 = [(q[0] - g.o[0]) / g.h[0], (q[1] - g.o[1]) / g.h[1]];
            for r in 0i64.. {
                for j in (cj - r).max(0)..=(cj + r).min(g.n[1] as i64 - 1) {
                    for i in (ci - r).max(0)..=(ci + r).min(g.n[0] as i64 - 1) {
                        if (i - ci).abs() != r && (j - cj).abs() != r { continue; }
                        for &[_, s] in g.at(i as usize, j as usize) { best = best.min(pt_seg(q, p[s as usize], p[(s as usize + 1) % p.len()])); }
                    }
                }
                // nearest possible point of any cell outside the visited block, per side that still has cells
                let lb = [(0usize, ci - r - 1, false), (0, ci + r + 1, true), (1, cj - r - 1, false), (1, cj + r + 1, true)].iter().filter(|&&(k, c, _)| c >= 0 && c < g.n[k] as i64)
                    .map(|&(k, c, hi)| (if hi { c as f64 - g0[k] } else { g0[k] - (c + 1) as f64 }).max(0.0) * g.h[k]).fold(f64::MAX, f64::min);
                if lb >= best { break; }
            }
        }
        best
    }
    /// the sheet offset that puts q strictly inside the face, if any
    pub fn shift_into(&self, q: P2) -> Option<P2> { self.shifts().into_iter().find(|s| self.inside_here([q[0] + s[0], q[1] + s[1]])) }
    pub fn inside(&self, q: P2) -> bool { self.shift_into(q).is_some() }
    /// distance from q (any sheet) to the boundary
    pub fn boundary_dist(&self, q: P2) -> f64 {
        self.shifts().into_iter().fold(f64::MAX, |best, s| self.dist_here([q[0] + s[0], q[1] + s[1]], best))
    }
    /// inside, or on the boundary within `tol`
    pub fn covers(&self, q: P2, tol: f64) -> bool { self.inside(q) || self.boundary_dist(q) <= tol }
    /// a 3D polyline on the surface in normalized UV, unwrapped and placed on the sheet where its middle is in the face
    pub fn polyline(&self, s: &dyn Surf, pts: &[V]) -> Vec<P2> {
        let mut prev = None;
        let mut uv: Vec<P2> = pts.iter().map(|&p| { let w = self.unwrap(prev, self.uv_near(s, p, prev)); prev = Some(w); w }).collect();
        let m = uv.len() / 2;
        let mid = if uv.len() % 2 == 0 { [(uv[m - 1][0] + uv[m][0]) / 2.0, (uv[m - 1][1] + uv[m][1]) / 2.0] } else { uv[m] };
        let sh = self.shift_into(mid).or_else(|| self.shifts().into_iter().min_by(|a, b| {
            let d = |s: &P2| self.poly.iter().flatten().map(|p| (p[0] - mid[0] - s[0]).dhypot(p[1] - mid[1] - s[1])).fold(f64::MAX, f64::min);
            d(a).total_cmp(&d(b))
        })).unwrap_or([0.0, 0.0]);
        for q in uv.iter_mut() { q[0] += sh[0]; q[1] += sh[1]; }
        uv
    }
    pub fn polygons(&self) -> &[Vec<P2>] { &self.poly }
    /// edges with a segment whose UV midpoint maps farther than `tol` from the segment's 3D midpoint (the straight UV
    /// segment does not follow the 3D chord, e.g. near a pole): a face mesh along them cannot meet `tol`. With the
    /// largest such distance of each edge.
    pub fn bent_edges(&self, s: &dyn Surf, tol: f64) -> Vec<(Id<Edge>, f64)> {
        let mut out: Vec<(Id<Edge>, f64)> = self.loops.iter().flatten().filter_map(|it| {
            let worst = it.uv.windows(2).zip(it.p.windows(2)).map(|(w, q)| {
                let r = self.raw([(w[0][0] + w[1][0]) / 2.0, (w[0][1] + w[1][1]) / 2.0]);
                norm(sub(s.point(r[0], r[1]), mulv(addv(q[0], q[1]), 0.5)))
            }).fold(0.0, f64::max);
            (worst > tol).then_some((it.e, worst))
        }).collect();
        out.sort_unstable_by_key(|e| e.0 .0);
        out.dedup_by(|a, b| { let same = a.0 == b.0; if same { b.1 = b.1.max(a.1); } same });
        out
    }
    /// edges whose tessellated segments cross or touch a non-adjacent segment of any loop (loops closer than the
    /// tessellation tolerance): these need a finer tessellation. With the number of such segment pairs of each edge.
    pub fn crossing_edges(&self) -> Vec<(Id<Edge>, usize)> {
        let segs: Vec<(P2, P2, Id<Edge>)> = self.loops.iter().flatten().flat_map(|it| it.uv.windows(2).map(move |w| (w[0], w[1], it.e))).collect();
        let mut idx: Vec<usize> = (0..segs.len()).collect();
        idx.sort_by(|&i, &j| segs[i].0[0].min(segs[i].1[0]).total_cmp(&segs[j].0[0].min(segs[j].1[0])));
        let mut hits: Vec<Id<Edge>> = vec![];
        for (k, &i) in idx.iter().enumerate() {
            let (a, b, ea) = segs[i];
            let xmax = a[0].max(b[0]);
            for &j in &idx[k + 1..] {
                let (c, d, eb) = segs[j];
                if c[0].min(d[0]) > xmax { break; }
                // segments sharing an end point meet there by construction
                if a == c || a == d || b == c || b == d { continue; }
                let (d1, d2, d3, d4) = (orient2d(c, d, a).0, orient2d(c, d, b).0, orient2d(a, b, c).0, orient2d(a, b, d).0);
                if d1 * d2 <= 0 && d3 * d4 <= 0 && !(d1 == 0 && d2 == 0) {
                    hits.push(ea); hits.push(eb);
                }
            }
        }
        hits.sort_unstable_by_key(|e| e.0);
        let mut out: Vec<(Id<Edge>, usize)> = vec![];
        for e in hits { match out.last_mut() { Some(l) if l.0 == e => l.1 += 1, _ => out.push((e, 1)) } }
        out
    }
}
fn centroid(p: &[P2]) -> P2 { let n = p.len().max(1) as f64; [p.iter().map(|q| q[0]).sum::<f64>() / n, p.iter().map(|q| q[1]).sum::<f64>() / n] }
