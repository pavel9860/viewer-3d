//! What the viewer needs beyond triangles: exact surface normals per triangle corner, and the B-rep edges as polylines.
//!
//! Normals: the unit normal of the face's surface at the corner's (u, v), outward (the face sense applied). A mesh
//! vertex shared by several faces has one normal per face, so normals are stored per triangle corner. Detail levels
//! take the normal of the nearest vertex of the same face of the full mesh (a vertex of a face never borrows the
//! normal of a neighbouring face, so creases stay sharp at every level).
//!
//! Edges: one polyline per used B-rep edge, tessellated to the edge chord (the face boundaries use the same points,
//! so the triangles meet exactly on the polyline). The kind says how the edge is drawn: `Smooth` when the normals of
//! its two faces agree within `SMOOTH_ANGLE` at every sample (a tangent edge), `Sharp` otherwise, `Boundary` when
//! only one face uses it. An edge whose two uses belong to the same face (a seam) is not an edge of the model's
//! shape and is dropped, as are degenerate edges (all points equal: a pole).
use kcore::dmath::Det;
use crate::geom::*;
use crate::par;
use crate::tess::Mesh;
use crate::trim::P2;
use std::collections::HashMap;

/// the normals of a triangle's three corners
pub type Corner = [[f32; 3]; 3];

/// two faces whose normals differ by less than this along an edge (radians, 1 degree) meet tangentially
pub const SMOOTH_ANGLE: f64 = std::f64::consts::PI / 180.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EdgeKind { Sharp = 0, Smooth = 1, Boundary = 2 }

/// one drawable B-rep edge; `faces` are indices into the tessellated face list (`u32::MAX`: none)
#[derive(Clone, Debug)]
pub struct MeshEdge { pub id: u32, pub kind: EdgeKind, pub faces: [u32; 2], pub pts: Vec<V> }

/// one face's use of an edge: its points and the face's unit normals there, in the edge's direction
pub struct EdgeUse { pub edge: u32, pub face: u32, pub pts: Vec<V>, pub nrm: Vec<V> }

/// Unit normal `cross(du, dv)` of a surface in the frame of `ev` (u mirrored for a reversed face, so this is outward)
/// at `q`. At a degenerate point (a pole, a cone apex) the normal is the limit, taken a small step toward `toward`
/// inside the face. None when no step gives a finite non-zero normal.
pub fn surface_normal(ev: &dyn Fn(P2) -> D2, q: P2, toward: P2) -> Option<V> {
    let at = |q: P2| -> Option<V> {
        let d = ev(q);
        let n = cross(d.u, d.v);
        let (l, s) = (norm(n), norm(d.u) * norm(d.v));
        // a parameter direction that has collapsed (a pole: the u speed is cos(v) = 6e-17, not 0) leaves a cross product
        // that is orthogonal to its factors but pure rounding noise in sign: only a speed ratio shows it
        let (su, sv) = (norm(d.u), norm(d.v));
        let collapsed = su.min(sv) <= 1e-7 * su.max(sv);
        (l.is_finite() && l > 1e-9 * s && l > 0.0 && !collapsed).then(|| mulv(n, 1.0 / l))
    };
    at(q).or_else(|| [1e-6, 1e-4, 1e-2, 5e-2].iter().find_map(|&t| at([q[0] + t * (toward[0] - q[0]), q[1] + t * (toward[1] - q[1])])))
}

/// Kind and faces of every edge from its uses (all faces' uses of all edges, in any order).
pub fn classify(mut uses: Vec<EdgeUse>) -> Vec<MeshEdge> {
    // deterministic order: by edge, then face
    uses.sort_by_key(|u| (u.edge, u.face));
    let mut out = vec![];
    let mut i = 0;
    while i < uses.len() {
        let mut j = i;
        while j < uses.len() && uses[j].edge == uses[i].edge { j += 1; }
        let g = &uses[i..j];
        i = j;
        let a = &g[0];
        if a.pts.windows(2).all(|w| norm(sub(w[1], w[0])) == 0.0) { continue; }
        let other = g.iter().find(|u| u.face != a.face);
        let (kind, faces) = match (g.len(), other) {
            (1, _) => (EdgeKind::Boundary, [a.face, u32::MAX]),
            // a seam: both uses are the same face's
            (_, None) => continue,
            (2, Some(b)) => {
                let cos = a.nrm.iter().zip(&b.nrm).map(|(x, y)| dot(*x, *y)).fold(1.0, f64::min);
                (if cos >= SMOOTH_ANGLE.dcos() { EdgeKind::Smooth } else { EdgeKind::Sharp }, [a.face, b.face])
            }
            // more than two uses (non-manifold): always drawn
            (_, Some(b)) => (EdgeKind::Sharp, [a.face, b.face]),
        };
        out.push(MeshEdge { id: a.edge, kind, faces, pts: a.pts.clone() });
    }
    out
}

/// nearest-point lookup over one face's vertices (normal per point): a k-d tree. Ties between equally near points go to
/// the first one of the scan order of a grid of cells of about two points each (rings of cells around the query's cell,
/// each ring in (dx, dy, dz) order, a cell's points in insertion order), the order the earlier grid search had: the key of
/// a candidate is (squared distance, ring, offset of its cell, index), so the result does not depend on the tree.
struct Cloud { pts: Vec<(V, [f32; 3])>, h: f64, lo: V, cells: Vec<[i32; 3]>, nodes: Vec<KdNode>, order: Vec<u32> }

/// a node: its bounding box, and either (first child, 0) or (start in `order`, count | LEAF_BIT)
struct KdNode { b: [f64; 6], a: u32, n: u32 }
const LEAF_BIT: u32 = 1 << 31;
const KD_LEAF: usize = 8;
type Key = (f64, i32, [i32; 3], u32);

impl Cloud {
    fn new(pts: Vec<(V, [f32; 3])>) -> Cloud {
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for (p, _) in &pts { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
        let ext = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max);
        let h = (ext / (pts.len() as f64 / 2.0).sqrt().ceil().max(1.0)).max(1e-300);
        let mut c = Cloud { pts, h, lo, cells: vec![], nodes: vec![], order: vec![] };
        c.cells = c.pts.iter().map(|x| c.cell(x.0)).collect();
        c.order = (0..c.pts.len() as u32).collect();
        let mut stack = vec![(0usize, c.pts.len(), 0usize)];
        c.nodes.push(KdNode { b: [0.0; 6], a: 0, n: 0 });
        while let Some((l, r, ni)) = stack.pop() {
            let mut bb = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];
            for &i in &c.order[l..r] { let q = c.pts[i as usize].0; for k in 0..3 { bb[k] = bb[k].min(q[k]); bb[k + 3] = bb[k + 3].max(q[k]); } }
            if r - l <= KD_LEAF { c.nodes[ni] = KdNode { b: bb, a: l as u32, n: (r - l) as u32 | LEAF_BIT }; continue; }
            let ax = (0..3).max_by(|&i, &j| (bb[i + 3] - bb[i]).total_cmp(&(bb[j + 3] - bb[j]))).unwrap();
            let mid = (l + r) / 2;
            let pts = &c.pts;
            c.order[l..r].select_nth_unstable_by(mid - l, |&x, &y| pts[x as usize].0[ax].total_cmp(&pts[y as usize].0[ax]).then(x.cmp(&y)));
            let first = c.nodes.len();
            c.nodes.push(KdNode { b: [0.0; 6], a: 0, n: 0 });
            c.nodes.push(KdNode { b: [0.0; 6], a: 0, n: 0 });
            c.nodes[ni] = KdNode { b: bb, a: first as u32, n: 0 };
            stack.push((l, mid, first));
            stack.push((mid, r, first + 1));
        }
        c
    }
    fn cell(&self, p: V) -> [i32; 3] { [0, 1, 2].map(|k| ((p[k] - self.lo[k]) / self.h).floor() as i32) }
    fn nearest(&self, p: V) -> [f32; 3] {
        let qc = self.cell(p);
        let key = |i: u32| -> Key {
            let (q, _) = &self.pts[i as usize];
            let off = [0, 1, 2].map(|k| self.cells[i as usize][k] - qc[k]);
            (dot(sub(*q, p), sub(*q, p)), off[0].abs().max(off[1].abs()).max(off[2].abs()), off, i)
        };
        let less = |a: &Key, b: &Key| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)).then(a.3.cmp(&b.3)) == std::cmp::Ordering::Less;
        let bd = |b: &[f64; 6]| (0..3).map(|k| { let d = (b[k] - p[k]).max(p[k] - b[k + 3]).max(0.0); d * d }).sum::<f64>();
        let mut best: Option<Key> = None;
        let mut stack = vec![(0u32, 0.0f64)];
        while let Some((ni, d)) = stack.pop() {
            // a box strictly farther than the best cannot hold a tie; the slack covers the rounding of the box distance
            if let Some(b) = &best { if d > b.0 * (1.0 + 1e-12) + 1e-300 { continue; } }
            let nd = &self.nodes[ni as usize];
            if nd.n & LEAF_BIT != 0 {
                for &i in &self.order[nd.a as usize..(nd.a + (nd.n & !LEAF_BIT)) as usize] {
                    let k = key(i);
                    if best.as_ref().map_or(true, |b| less(&k, b)) { best = Some(k); }
                }
                continue;
            }
            let (d0, d1) = (bd(&self.nodes[nd.a as usize].b), bd(&self.nodes[nd.a as usize + 1].b));
            if d0 < d1 { stack.push((nd.a + 1, d1)); stack.push((nd.a, d0)); } else { stack.push((nd.a, d0)); stack.push((nd.a + 1, d1)); }
        }
        self.pts[best.map_or(0, |b| b.3) as usize].1
    }
}

/// Normals for the corners of a coarser triangulation (`pos`, `tri`, face id per triangle `tag`) of `full`: the
/// normal of the nearest vertex of the same face in `full`.
pub fn transfer_normals(full: &Mesh, pos: &[V], tri: &[[u32; 3]], tag: &[u32], workers: usize) -> Vec<Corner> {
    let nf = tag.iter().chain(&full.face).copied().max().map_or(0, |m| m as usize + 1);
    // the (position, normal) points of each face of the full mesh, one per (vertex, face)
    let mut by_face: Vec<Vec<(V, [f32; 3])>> = vec![vec![]; nf];
    let mut seen: std::collections::HashSet<u64> = Default::default();
    for ((t, &f), n) in full.tri.iter().zip(&full.face).zip(&full.nrm) {
        for k in 0..3 { if seen.insert(t[k] as u64 | (f as u64) << 32) { by_face[f as usize].push((full.pos[t[k] as usize], n[k])); } }
    }
    // the level's corners grouped by face
    let mut corners: Vec<Vec<(u32, u8)>> = vec![vec![]; nf];
    for (i, &f) in tag.iter().enumerate() { for k in 0..3 { corners[f as usize].push((i as u32, k)); } }
    let res: Vec<Vec<[f32; 3]>> = par::map(nf, workers, |f| {
        if corners[f].is_empty() || by_face[f].is_empty() { return vec![[0.0; 3]; corners[f].len()]; }
        let cl = Cloud::new(by_face[f].clone());
        corners[f].iter().map(|&(t, k)| cl.nearest(pos[tri[t as usize][k as usize] as usize])).collect()
    });
    let mut out = vec![[[0.0f32; 3]; 3]; tri.len()];
    for (f, r) in res.iter().enumerate() { for (&(t, k), n) in corners[f].iter().zip(r) { out[t as usize][k as usize] = *n; } }
    out
}

/// Exact surface normals for the corners of a coarser triangulation: each corner's vertex is taken to the nearest point
/// of its face's surface (`Surf::uv_of`) and the surface normal there is evaluated (outward: the face sense applied).
/// `faces[tag]` is the face of a triangle's tag. Where that fails (no finite normal, a pole; or the nearest point is
/// farther from the vertex than `max_off`, as for a surface whose parameter search did not converge) the corner keeps
/// the normal in `fallback` (e.g. the nearest-vertex transfer). Returns the corners and how many took the fallback.
pub fn exact_normals(b: &crate::topo::Body, faces: &[crate::topo::Id<crate::topo::Face>], pos: &[V], tri: &[[u32; 3]], tag: &[u32], max_off: f64, fallback: &[Corner], workers: usize) -> (Vec<Corner>, usize) {
    let mut corners: Vec<Vec<(u32, u8)>> = vec![vec![]; faces.len()];
    for (i, &f) in tag.iter().enumerate() { for k in 0..3 { corners[f as usize].push((i as u32, k)); } }
    let res: Vec<Vec<Option<[f32; 3]>>> = par::map(faces.len(), workers, |f| {
        let fc = b.faces.get(faces[f]);
        let s = fc.surface.as_ref();
        let sg = if fc.sense { 1.0 } else { -1.0 };
        let mut memo: HashMap<u32, Option<[f32; 3]>> = HashMap::new();
        corners[f].iter().map(|&(t, k)| {
            let v = tri[t as usize][k as usize];
            *memo.entry(v).or_insert_with(|| {
                let p = pos[v as usize];
                let uv = s.uv_of(p);
                if !uv[0].is_finite() || !uv[1].is_finite() { return None; }
                let d = s.ev(uv[0], uv[1]);
                if !(norm(sub(d.p, p)) <= max_off) { return None; }
                let n = mulv(cross(d.u, d.v), sg);
                let (l, sc) = (norm(n), norm(d.u) * norm(d.v));
                (l.is_finite() && l > 1e-9 * sc && l > 0.0).then(|| mulv(n, 1.0 / l).map(|x| x as f32))
            })
        }).collect()
    });
    let mut out = fallback.to_vec();
    let mut fell = 0;
    for (f, r) in res.iter().enumerate() {
        for (&(t, k), n) in corners[f].iter().zip(r) {
            match n { Some(n) => out[t as usize][k as usize] = *n, None => fell += 1 }
        }
    }
    (out, fell)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// the k-d tree returns what a scan of every point by the key (distance, ring, cell offset, index) returns, also on a
    /// lattice where many points are equally near, and on a few points far from the queries
    #[test]
    fn cloud_nearest_matches_the_scan_order_key() {
        let mut s = 12345u64;
        let mut rnd = move || { s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (s >> 33) as f64 / (1u64 << 31) as f64 };
        for lattice in [false, true] {
            let pts: Vec<(V, [f32; 3])> = (0..300).map(|i| {
                let p = if lattice { [(i % 7) as f64, ((i / 7) % 6) as f64, (i % 3) as f64] } else { [rnd() * 10.0, rnd() * 0.01, rnd() * 3.0] };
                (p, [i as f32, 0.0, 0.0])
            }).collect();
            let c = Cloud::new(pts.clone());
            for _ in 0..500 {
                let q = if lattice { [rnd() * 8.0 - 1.0, rnd() * 7.0 - 0.5, rnd() * 4.0].map(|x| (x * 2.0).round() / 2.0) } else { [rnd() * 14.0 - 2.0, rnd() * 0.05, rnd() * 5.0] };
                let qc = c.cell(q);
                let key = |i: usize| { let off = [0, 1, 2].map(|k| c.cells[i][k] - qc[k]); let d = sub(pts[i].0, q); (dot(d, d), off[0].abs().max(off[1].abs()).max(off[2].abs()), off, i) };
                let want = (0..pts.len()).map(key).min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)).then(a.3.cmp(&b.3))).unwrap().3;
                assert_eq!(c.nearest(q), pts[want].1);
            }
        }
    }
}
