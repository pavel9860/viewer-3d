//! Refinement of a face's UV triangulation to a chordal tolerance, shared by the STEP (`tess`) and CGM (`cgm_mesh`)
//! meshers: Delaunay refinement in the surface's curvature metric.
//!
//! The triangulation is kept Delaunay in the metric (Lawson flips with a robust in-circle test after every
//! insertion), and triangles are taken from a queue: one whose interior edge midpoints or centroid lie more than the
//! chord off the surface gets a new point, at the midpoint of its longest edge when the worst violation is on that
//! edge (strips along straight directions stay long), else at its centroid. Boundary edges are never flipped or
//! split, so a face keeps the edge points it shares with its neighbours. Inserting one point at a time and restoring
//! Delaunay at once keeps triangle shapes good whatever the starting triangulation (ear clipping makes fans across
//! the face); refining by bisection alone keeps the shapes it starts from, and multiplied needles (a sphere at chord
//! 1e-3 of its radius / 1e4: 768k triangles for ~36k needed). Chordal checks alone also accept needles whose vertices
//! lie on the surface but whose planes cut across it (Schwarz's lantern); Delaunay in the metric excludes them.
use crate::geom::*;
use crate::trim::P2;
use crate::fxhash::{FxMap, FxSet};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug)]
pub struct Opts {
    /// chordal tolerance (model units)
    pub chord: f64,
    /// triangle budget
    pub max_tris: usize,
    /// the surface is a plane: every facet is exact, so only the interior edges between two points of one B-rep edge
    /// are split (no Delaunay legalization, no deviation checks)
    pub flat: bool,
}

/// result of `refine`
#[derive(Clone, Copy, Debug, Default)]
pub struct Outcome {
    /// the triangle budget ran out before every triangle met the chord
    pub coarse: bool,
    /// largest measured chord deviation (edge midpoints and triangle centroids)
    pub dev: f64,
    /// triangles by their largest deviation (edges and centroid), see `dev_bin`
    pub hist: [u32; DEV_BINS],
}

/// bins of the deviation histogram: 4 per octave of the deviation over the chord, 2^-6 chord and below in bin 0, 4 chords and up in the last
pub const DEV_BINS: usize = 32;
/// the bin of a deviation `dev` for tolerance `chord`
pub fn dev_bin(dev: f64, chord: f64) -> usize {
    let r = dev / chord;
    if !(r > 0.0) { 0 } else { ((4.0 * r.log2() + 24.0).floor().max(0.0) as usize).min(DEV_BINS - 1) }
}
/// the deviation (in units of the chord) that the fraction `q` of the triangles in `hist` stay within, as the upper end of its bin
pub fn dev_quantile(hist: &[u32; DEV_BINS], q: f64) -> f64 {
    let total: u64 = hist.iter().map(|&x| x as u64).sum();
    if total == 0 { return 0.0; }
    let need = (q * total as f64).ceil() as u64;
    let mut acc = 0u64;
    for (i, &c) in hist.iter().enumerate() { acc += c as u64; if acc >= need { return 2f64.powf((i as f64 + 1.0 - 24.0) / 4.0); } }
    2f64.powf((DEV_BINS as f64 - 24.0) / 4.0)
}

fn ekey(a: usize, c: usize) -> (usize, usize) { (a.min(c), a.max(c)) }
const NONE: usize = usize::MAX;

/// Anisotropic metric at `q`: each parameter direction scaled by its speed and the root of its normal curvature (the
/// chordal error of a step h is ~ k h^2 / 8, so equal metric lengths mean equal chord errors), floored so that
/// straight directions allow aspect ratios up to 100. Needs true second derivatives from `ev`: without them every
/// direction reads as straight and the metric collapses. `ev` evaluates the surface at a UV point of the
/// triangulation.
pub fn metric(ev: &dyn Fn(P2) -> D2, q: P2) -> [f64; 2] { metric_of(&ev(q)) }

/// `uv` through the metric `m`
fn apply(m: [f64; 2], uv: P2) -> P2 { [m[0] * uv[0], m[1] * uv[1]] }

/// a triangulation with neighbours: `nb[t][k]` is the triangle across edge k (t[k] -> t[k+1]), NONE on a boundary
/// edge or an edge of more than two triangles (fixed: never flipped or split)
struct Mesh<'a> {
    ev: &'a dyn Fn(P2) -> D2,
    /// the surface to first order (point and tangent plane: enough for deviations; cheaper than `ev` on NURBS)
    ev1: &'a dyn Fn(P2) -> D2,
    /// two of the given points on one B-rep edge (see `refine`): an edge between them is never created by a flip
    same_edge: &'a dyn Fn(usize, usize) -> bool,
    /// the given points are 0..n0
    n0: usize,
    uv: &'a mut Vec<P2>,
    pos: &'a mut Vec<V>,
    /// the surface at each point's UV: errors are the surface's own interpolation error. Boundary points are the
    /// shared edge points, which may lie off this surface by the tolerance the caller accepted; measuring against them
    /// asks refinement to remove an offset it cannot change
    on: Vec<V>,
    tri: Vec<[usize; 3]>,
    nb: Vec<[usize; 3]>,
    /// per edge: chord error at its midpoint and length in the metric
    edge: FxMap<(usize, usize), (f64, f64)>,
    /// per triangle: its centroid's chord deviation, NaN until measured (and after the triangle changes)
    cent: Vec<f64>,
    /// every edge of the triangulation: a flip must not create one that exists already (where a ring is pinched, the
    /// new diagonal can be an edge elsewhere: the mesh would fold, non-manifold)
    edges: FxSet<(usize, usize)>,
    flips: usize,
    /// the chordal tolerance
    chord: f64,
}

impl Mesh<'_> {
    /// chord error at the edge's midpoint (the second value is unused: kept 0)
    fn edge_info(&mut self, a: usize, c: usize) -> (f64, f64) {
        if let Some(&x) = self.edge.get(&ekey(a, c)) { return x; }
        let m = [(self.uv[a][0] + self.uv[c][0]) / 2.0, (self.uv[a][1] + self.uv[c][1]) / 2.0];
        let x = (off(self.ev1, m, mulv(addv(self.on[a], self.on[c]), 0.5)), 0.0);
        self.edge.insert(ekey(a, c), x);
        x
    }
    /// triangle t has no area in UV to rounding (its vertices on one line)
    fn sliver(&self, t: usize) -> bool {
        let [a, b, c] = self.tri[t].map(|i| self.uv[i]);
        let ar = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs();
        let l2 = [(a, b), (b, c), (c, a)].iter().map(|(p, q)| (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).fold(0.0, f64::max);
        ar <= 1e-10 * l2
    }
    fn cent_dev(&mut self, t: usize) -> f64 {
        if self.cent.len() < self.tri.len() { self.cent.resize(self.tri.len(), f64::NAN); }
        if self.cent[t].is_nan() {
            let x = self.tri[t];
            self.cent[t] = off(self.ev1, self.centroid(t), mulv(addv(addv(self.on[x[0]], self.on[x[1]]), self.on[x[2]]), 1.0 / 3.0));
        }
        self.cent[t]
    }
    /// triangle t is folded over: its counter-clockwise UV order gives a normal against the surface's at its centroid
    /// (a facet across a tube or a ring wider than the surface bends: the chord checks accept it when its edge midpoints
    /// and centroid happen to lie near the surface). Only triangles larger than the chord can fold meaningfully: smaller
    /// ones are within the noise of the boundary points.
    fn folded(&mut self, t: usize) -> bool {
        let x = self.tri[t];
        let [a, b, c] = x.map(|i| self.on[i]);
        let g = cross(sub(b, a), sub(c, a));
        let big = [(a, b), (b, c), (c, a)].iter().any(|(p, q)| norm(sub(*p, *q)) > 4.0 * self.chord);
        if !big { return false; }
        let d = (self.ev1)(self.centroid(t));
        let n = cross(d.u, d.v);
        let (gl, nl) = (norm(g), norm(n));
        gl > 0.0 && nl > 0.0 && dot(g, n) < 0.0
    }
    fn centroid(&self, t: usize) -> P2 { let [a, b, c] = self.tri[t]; [(self.uv[a][0] + self.uv[b][0] + self.uv[c][0]) / 3.0, (self.uv[a][1] + self.uv[b][1] + self.uv[c][1]) / 3.0] }
    /// a new point at `q`, with the metric there (one surface evaluation)
    fn add(&mut self, q: P2) -> (usize, [f64; 2]) { let d = (self.ev)(q); self.uv.push(q); self.pos.push(d.p); self.on.push(d.p); (self.uv.len() - 1, metric_of(&d)) }
    /// the index k' at which triangle u has the edge c -> a (the reverse of t's edge a -> c)
    fn back(&self, u: usize, a: usize, c: usize) -> usize { (0..3).find(|&k| self.tri[u][k] == c && self.tri[u][(k + 1) % 3] == a).unwrap() }
    /// triangle `x` across the edge p -> q (its own edge q -> p) now has the neighbour `to` (one edge, not every
    /// pointer to the old triangle: a triangle may border both halves of a quad)
    fn repoint(&mut self, x: usize, p: usize, q: usize, to: usize) { if x != NONE { let k = self.back(x, p, q); self.nb[x][k] = to; } }

    /// Lawson flips from the given edges until every reachable edge is Delaunay in the metric (taken at each quad's
    /// centre, so the two diagonals are judged alike and flips cannot cycle); touched triangles go to `touched`
    /// `at`: the metric for every flip of this call (the one at a new point: one linear map for the whole cavity, so
    /// the flips terminate as plain Delaunay ones do); None: each quad's own, the mean of its four vertices' metrics
    /// `vm` (the initial pass, bounded by the budget; one surface evaluation per point, not per candidate quad)
    fn legalize(&mut self, mut stack: Vec<(usize, usize)>, touched: &mut Vec<usize>, at: Option<[f64; 2]>, vm: &[[f64; 2]]) {
        while let Some((t, k)) = stack.pop() {
            let u = self.nb[t][k];
            if u == NONE { continue; }
            let (a, c, b) = (self.tri[t][k], self.tri[t][(k + 1) % 3], self.tri[t][(k + 2) % 3]);
            let ku = self.back(u, a, c);
            let d = self.tri[u][(ku + 2) % 3];
            if b == d || self.edges.contains(&ekey(b, d)) || (b < self.n0 && d < self.n0 && (self.same_edge)(b, d)) { continue; }
            let sc = at.unwrap_or_else(|| [0, 1].map(|j| (vm[a][j] + vm[b][j] + vm[c][j] + vm[d][j]) / 4.0));
            let q = |i: usize| apply(sc, self.uv[i]);
            let (pa, pc, pb, pd) = (q(a), q(c), q(b), q(d));
            if crate::exact::orient2d(pa, pd, pb).0 <= 0 || crate::exact::orient2d(pd, pc, pb).0 <= 0 { continue; }
            if crate::exact::incircle(pa, pc, pb, pd).0 <= 0 { continue; }
            if self.flips == 0 { return; }
            self.flips -= 1;
            self.edges.remove(&ekey(a, c));
            self.edges.insert(ekey(b, d));
            // outer neighbours: of t across (c, b) and (b, a); of u across (a, d) and (d, c)
            let (n_cb, n_ba) = (self.nb[t][(k + 1) % 3], self.nb[t][(k + 2) % 3]);
            let (n_ad, n_dc) = (self.nb[u][(ku + 1) % 3], self.nb[u][(ku + 2) % 3]);
            self.tri[t] = [a, d, b];
            self.nb[t] = [n_ad, u, n_ba];
            self.tri[u] = [d, c, b];
            self.nb[u] = [n_dc, n_cb, t];
            self.repoint(n_ad, a, d, t);
            self.repoint(n_cb, c, b, u);
            touched.extend([t, u]);
            stack.extend([(t, 0), (t, 2), (u, 0), (u, 1)]);
        }
    }

    /// a new point inside triangle t (its centroid): t becomes three triangles
    fn insert(&mut self, t: usize, touched: &mut Vec<usize>) {
        let q = self.centroid(t);
        let (v, sc) = self.add(q);
        let [a, b, c] = self.tri[t];
        let [n0, n1, n2] = self.nb[t];
        self.edges.extend([ekey(a, v), ekey(b, v), ekey(c, v)]);
        let (t1, t2) = (self.tri.len(), self.tri.len() + 1);
        self.tri[t] = [a, b, v];
        self.nb[t] = [n0, t1, t2];
        self.tri.push([b, c, v]);
        self.nb.push([n1, t2, t]);
        self.tri.push([c, a, v]);
        self.nb.push([n2, t, t1]);
        self.repoint(n1, b, c, t1);
        self.repoint(n2, c, a, t2);
        touched.extend([t, t1, t2]);
        self.legalize(vec![(t, 0), (t1, 0), (t2, 0)], touched, Some(sc), &[]);
    }

    /// a new point at the midpoint of the interior edge k of triangle t: both triangles of the edge are halved
    fn split(&mut self, t: usize, k: usize, touched: &mut Vec<usize>) {
        let u = self.nb[t][k];
        let (a, c, b) = (self.tri[t][k], self.tri[t][(k + 1) % 3], self.tri[t][(k + 2) % 3]);
        let ku = self.back(u, a, c);
        let d = self.tri[u][(ku + 2) % 3];
        let q = [(self.uv[a][0] + self.uv[c][0]) / 2.0, (self.uv[a][1] + self.uv[c][1]) / 2.0];
        let (v, sc) = self.add(q);
        let (n_cb, n_ba) = (self.nb[t][(k + 1) % 3], self.nb[t][(k + 2) % 3]);
        let (n_ad, n_dc) = (self.nb[u][(ku + 1) % 3], self.nb[u][(ku + 2) % 3]);
        self.edges.remove(&ekey(a, c));
        self.edges.extend([ekey(a, v), ekey(v, c), ekey(b, v), ekey(d, v)]);
        let (t2, u2) = (self.tri.len(), self.tri.len() + 1);
        self.tri[t] = [a, v, b];
        self.nb[t] = [u2, t2, n_ba];
        self.tri.push([v, c, b]);
        self.nb.push([u, n_cb, t]);
        self.tri[u] = [c, v, d];
        self.nb[u] = [t2, u2, n_dc];
        self.tri.push([v, a, d]);
        self.nb.push([t, n_ad, u]);
        self.repoint(n_cb, c, b, t2);
        self.repoint(n_ad, a, d, u2);
        touched.extend([t, t2, u, u2]);
        self.legalize(vec![(t, 2), (t2, 1), (u, 2), (u2, 1)], touched, Some(sc), &[]);
    }
}

/// chordal deviation of a facet point `p`: its distance to the surface, found from the surface point at `q` (the
/// facet point's UV guess) by one step to the foot in the tangent plane and a re-evaluation there, so the result is
/// the distance to a surface point (never below the true distance) and the tangential offset of an uneven
/// parametrization is not counted as deviation. Measuring only the offset along the normal at `q` understated the
/// distance where the foot lies a good way from `q` (a torus: facets 1.3 to 2.7 chords off while reporting the chord)
fn off(ev1: &dyn Fn(P2) -> D2, q: P2, p: V) -> f64 {
    let d = ev1(q);
    let r = sub(p, d.p);
    let (a, b, c) = (dot(d.u, d.u), dot(d.u, d.v), dot(d.v, d.v));
    let det = a * c - b * b;
    let n = cross(d.u, d.v);
    let l = norm(n);
    let normal = if l > 0.0 { dot(r, n).abs() / l } else { norm(r) };
    if !(det > 1e-300 * a * c) || !(l > 0.0) { return normal; }
    let (r1, r2) = (dot(r, d.u), dot(r, d.v));
    let g = [q[0] + (c * r1 - b * r2) / det, q[1] + (a * r2 - b * r1) / det];
    norm(sub(ev1(g).p, p)).min(norm(r))
}

/// the metric from an evaluated point
fn metric_of(d: &D2) -> [f64; 2] {
    let n = unit(cross(d.u, d.v));
    let (lu, lv) = (norm(d.u).max(1e-300), norm(d.v).max(1e-300));
    let (ku, kv) = ((dot(n, d.uu) / (lu * lu)).abs(), (dot(n, d.vv) / (lv * lv)).abs());
    let k0 = 1e-4 * ku.max(kv).max(1e-300);
    [lu * ku.max(k0).sqrt(), lv * kv.max(k0).sqrt()]
}

/// Refines the triangulation `tri` of the points `uv` (3D positions `pos`, on the surface `ev`) until every triangle
/// is within `o.chord` of the surface (measured between the surface and the facets through the surface points at
/// the vertices' UV). Boundary edges (used by one triangle of the given triangulation) are never split or flipped.
/// `same_edge(a, c)`: the two points lie on one B-rep edge, so an interior edge between them would duplicate a
/// boundary edge of the neighbouring face (non-manifold connectivity); such edges are always split. New points are
/// appended to `uv` and `pos` in order; `tri` is replaced.
pub fn refine(ev: &dyn Fn(P2) -> D2, uv: &mut Vec<P2>, pos: &mut Vec<V>, tri: &mut Vec<[usize; 3]>, same_edge: &dyn Fn(usize, usize) -> bool, o: &Opts) -> Outcome { refine_with(ev, ev, uv, pos, tri, same_edge, o) }

/// as `refine`, with `ev1`: the surface to first order only, used for the deviation checks
pub fn refine_with(ev: &dyn Fn(P2) -> D2, ev1: &dyn Fn(P2) -> D2, uv: &mut Vec<P2>, pos: &mut Vec<V>, tri: &mut Vec<[usize; 3]>, same_edge: &dyn Fn(usize, usize) -> bool, o: &Opts) -> Outcome {
    let (on, vm): (Vec<V>, Vec<[f64; 2]>) = if o.flat { (pos.clone(), vec![]) } else { uv.iter().map(|&q| { let d = ev(q); (d.p, metric_of(&d)) }).unzip() };
    // neighbours: an edge of exactly two triangles in opposite directions is interior; any other is fixed
    let mut by: FxMap<(usize, usize), Vec<(usize, usize)>> = FxMap::with_capacity_and_hasher(tri.len() * 2, Default::default());
    for (t, x) in tri.iter().enumerate() { for k in 0..3 { by.entry(ekey(x[k], x[(k + 1) % 3])).or_default().push((t, k)); } }
    let mut nb = vec![[NONE; 3]; tri.len()];
    for v in by.values() {
        if let [(t, k), (u, l)] = v[..] { if tri[t][k] == tri[u][(l + 1) % 3] && tri[u][l] == tri[t][(k + 1) % 3] { nb[t][k] = u; nb[u][l] = t; } }
    }
    let n0 = uv.len();
    let edges: FxSet<(usize, usize)> = by.keys().copied().collect();
    let flips = 64 * (tri.len() + o.max_tris) + 1024;
    let mut m = Mesh { ev, ev1, same_edge, n0, uv, pos, on, tri: std::mem::take(tri), nb, edge: FxMap::default(), cent: vec![], edges, flips, chord: o.chord };
    // the given triangulation made Delaunay first
    let mut touched = vec![];
    let all: Vec<(usize, usize)> = (0..m.tri.len()).flat_map(|t| (0..3).map(move |k| (t, k))).collect();
    m.flips = 8 * m.tri.len() + 1024;
    if !o.flat { m.legalize(all, &mut touched, None, &vm); }
    m.flips = flips;
    let mut queue: VecDeque<usize> = (0..m.tri.len()).collect();
    let mut folded_left = 2000 + 8 * m.tri.len() as i64;
    let mut out = Outcome::default();
    while let Some(t) = queue.pop_front() {
        let x = m.tri[t];
        // a triangle with two vertices at one 3D point (on a pole segment: one surface point, two UV values) has no
        // area and is dropped from the mesh; it carries no surface to refine (its neighbours carry the shared edge)
        if (0..3).any(|k| m.pos[x[k]] == m.pos[x[(k + 1) % 3]]) { continue; }
        // worst interior edge, longest interior edge (metric), an interior edge on one B-rep edge
        let (mut worst, mut wk, mut same) = (0.0f64, NONE, NONE);
        // the error of the triangle's fixed (boundary) edges: they cannot be split, so near them the centroid can come
        // no closer to the surface than they are (a boundary sampled to the chord in 3D may lie farther off this
        // surface where its UV parametrization curves); without this floor such triangles are refined forever
        let mut fixed = 0.0f64;
        // an edge of a sliver that could not be flipped away is fixed too: splitting it would put the new point on the
        // sliver's own line, next to its third vertex, and make more slivers
        if o.flat {
            // a plane: only an interior edge between two points of one B-rep edge needs work
            let same = (0..3).find(|&k| { let (a, c) = (x[k], x[(k + 1) % 3]); m.nb[t][k] != NONE && a < n0 && c < n0 && same_edge(a, c) });
            let Some(k) = same else { continue };
            if m.tri.len() + 2 > o.max_tris { out.coarse = true; break; }
            touched.clear();
            m.split(t, k, &mut touched);
            touched.sort_unstable();
            touched.dedup();
            queue.extend(touched.iter().copied());
            continue;
        }
        let sliver_t = m.sliver(t);
        for k in 0..3 {
            let u = m.nb[t][k];
            if u == NONE || sliver_t || m.sliver(u) { fixed = fixed.max(m.edge_info(x[k], x[(k + 1) % 3]).0); continue; }
            let (a, c) = (x[k], x[(k + 1) % 3]);
            if a < n0 && c < n0 && same_edge(a, c) { same = k; }
            let (e, _) = m.edge_info(a, c);
            if e > worst { worst = e; wk = k; }
        }
        let ec = m.cent_dev(t);
        // an error that cannot be measured (the surface does not evaluate there) is no reason to refine: the face is
        // reported coarse instead of filling with points
        if worst.is_nan() || ec.is_nan() { out.coarse = true; continue; }
        let folded = !sliver_t && folded_left > 0 && m.folded(t);
        // a triangle refined for its orientation alone: a surface whose parametrization doubles back (a flat ruled strip
        // between two curves that cross) turns facets over at every scale, so these refinements are limited
        if folded && same == NONE && worst <= o.chord && ec <= o.chord.max(fixed) { folded_left -= 1; }
        if same == NONE && worst <= o.chord && ec <= o.chord.max(fixed) && !folded { continue; }
        if m.tri.len() + 2 > o.max_tris { out.coarse = true; break; }
        touched.clear();
        if same != NONE { m.split(t, same, &mut touched); }
        else if worst > o.chord { m.split(t, wk, &mut touched); }
        else { m.insert(t, &mut touched); }
        touched.sort_unstable();
        touched.dedup();
        if m.cent.len() < m.tri.len() { m.cent.resize(m.tri.len(), f64::NAN); }
        for &x in &touched { m.cent[x] = f64::NAN; }
        queue.extend(touched.iter().copied());
    }
    // the deviation left: every edge (boundary ones included) and every centroid
    if o.flat { out.hist[0] = m.tri.len() as u32; }
    for t in 0..m.tri.len() {
        if o.flat { break; }
        let x = m.tri[t];
        let mut d = m.cent_dev(t);
        for k in 0..3 { d = d.max(m.edge_info(x[k], x[(k + 1) % 3]).0); }
        out.dev = out.dev.max(d);
        out.hist[dev_bin(d, o.chord)] += 1;
    }
    if m.flips == 0 { out.coarse = true; }
    *tri = m.tri;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use kcore::dmath::Det;
    /// a thin half-cylinder strip (radius 40, height 5, u = arc length) sampled along its rims, ear-clipped (a fan onto
    /// the rows) and refined: the facets must lie along the surface (area and normals), not across it (Schwarz's
    /// lantern: before the complete flips this strip meshed to 1.3x its area with facets 66x their UV area)
    #[test]
    fn thin_cylinder_strip_has_no_lantern() {
        let r = 40.0;
        let ev = |q: P2| {
            let (s, c) = (q[0] / r).dsin_cos();
            D2 { p: [q[1], r * c, r * s], u: [0.0, -s, c], v: [1.0, 0.0, 0.0], uu: [0.0, -c / r, -s / r], uv: [0.0; 3], vv: [0.0; 3] }
        };
        let (u0, u1, n) = (std::f64::consts::PI * r, 2.0 * std::f64::consts::PI * r, 32);
        let mut ring: Vec<P2> = (0..=n).map(|k| [u0 + (u1 - u0) * k as f64 / n as f64, -2.5]).collect();
        ring.extend([[u1, -1.25], [u1, 0.0], [u1, 1.25]]);
        ring.extend((0..=n).rev().map(|k| [u0 + (u1 - u0) * k as f64 / n as f64, 2.5]));
        ring.extend([[u0, 1.25], [u0, 0.0], [u0, -1.25]]);
        let (mut uv, mut tri) = crate::tri::triangulate(&[ring]);
        let mut pos: Vec<V> = uv.iter().map(|&q| ev(q).p).collect();
        let out = refine(&ev, &mut uv, &mut pos, &mut tri, &|_, _| false, &Opts { chord: 0.11, max_tris: 200_000, flat: false });
        assert!(!out.coarse && out.dev <= 0.11, "{out:?}");
        let exact = (u1 - u0) * 5.0;
        let mut a = 0.0;
        for t in &tri {
            let [p, q, s] = t.map(|i| pos[i]);
            let n = cross(sub(q, p), sub(s, p));
            a += 0.5 * norm(n);
            let c = [(uv[t[0]][0] + uv[t[1]][0] + uv[t[2]][0]) / 3.0, (uv[t[0]][1] + uv[t[1]][1] + uv[t[2]][1]) / 3.0];
            let d = ev(c);
            let sn = unit(cross(d.u, d.v));
            assert!(dot(unit(n), sn).abs() > 0.99, "facet {t:?} tilted off the surface");
        }
        assert!((a - exact).abs() < 1e-3 * exact, "area {a} of {exact}");
        assert!(tri.len() < 200, "{} triangles for a strip", tri.len());
    }

    /// a facet over the top of a torus ring (R = 10, tube radius 1.5, chord tolerance 1): its base is a chord of the ring
    /// (half a radian: 0.31 of sag) and its apex lies on the surface just past the top toward the axis, yet nearer the
    /// axis than the chord is nowhere near: the facet lies the other way up. Every measure the refinement takes along the
    /// surface normal (edge midpoints, centroid: the normal is vertical here, the offset sideways) passes. It must be split.
    #[test]
    fn a_facet_turned_over_by_the_curvature_of_a_ring_is_split() {
        let (rr, r) = (10.0, 1.5);
        let ev = |q: P2| {
            let (sa, ca) = q[0].dsin_cos();
            let (sb, cb) = q[1].dsin_cos();
            let w = rr + r * cb;
            D2 { p: [w * ca, w * sa, r * sb], u: [-w * sa, w * ca, 0.0], v: [-r * sb * ca, -r * sb * sa, r * cb],
                 uu: [-w * ca, -w * sa, 0.0], uv: [r * sb * sa, -r * sb * ca, 0.0], vv: [-r * cb * ca, -r * cb * sa, -r * sb] }
        };
        let top = std::f64::consts::FRAC_PI_2;
        let (mut uv, mut tri) = (vec![[0.0, top], [0.5, top], [0.25, top + 0.1]], vec![[0usize, 1, 2]]);
        let mut pos: Vec<V> = uv.iter().map(|&q| ev(q).p).collect();
        let turned = |uv: &[P2], pos: &[V], t: &[usize; 3]| {
            let g = cross(sub(pos[t[1]], pos[t[0]]), sub(pos[t[2]], pos[t[0]]));
            let c = [(uv[t[0]][0] + uv[t[1]][0] + uv[t[2]][0]) / 3.0, (uv[t[0]][1] + uv[t[1]][1] + uv[t[2]][1]) / 3.0];
            let d = ev(c);
            dot(g, cross(d.u, d.v)) < 0.0
        };
        assert!(turned(&uv, &pos, &tri[0]), "the starting facet is not turned over: the case tests nothing");
        // with a large enough chord the edge and centroid checks accept it
        let out = refine(&ev, &mut uv, &mut pos, &mut tri, &|_, _| false, &Opts { chord: 1.0, max_tris: 10_000, flat: false });
        assert!(!out.coarse && tri.len() > 1, "{} triangles", tri.len());
        // the facet's base is a boundary edge, which refinement never splits: the facet itself is gone, replaced by
        // facets around a new point (the boundary's own sampling has to be fine enough for the rest)
        assert!(!tri.contains(&[0, 1, 2]) && tri.iter().all(|t| t.iter().any(|&i| i >= 3)), "{tri:?}");
    }
}
