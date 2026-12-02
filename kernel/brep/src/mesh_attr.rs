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
                (if cos >= SMOOTH_ANGLE.cos() { EdgeKind::Smooth } else { EdgeKind::Sharp }, [a.face, b.face])
            }
            // more than two uses (non-manifold): always drawn
            (_, Some(b)) => (EdgeKind::Sharp, [a.face, b.face]),
        };
        out.push(MeshEdge { id: a.edge, kind, faces, pts: a.pts.clone() });
    }
    out
}

/// nearest-point lookup over one face's vertices (normal per point): a hash grid of about two points per cell
struct Cloud { pts: Vec<(V, [f32; 3])>, h: f64, lo: V, hi: V, cells: HashMap<[i32; 3], Vec<u32>> }
impl Cloud {
    fn new(pts: Vec<(V, [f32; 3])>) -> Cloud {
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for (p, _) in &pts { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
        let ext = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max);
        let h = (ext / (pts.len() as f64 / 2.0).sqrt().ceil().max(1.0)).max(1e-300);
        let mut c = Cloud { pts, h, lo, hi, cells: HashMap::new() };
        for i in 0..c.pts.len() { let k = c.cell(c.pts[i].0); c.cells.entry(k).or_default().push(i as u32); }
        c
    }
    fn cell(&self, p: V) -> [i32; 3] { [0, 1, 2].map(|k| ((p[k] - self.lo[k]) / self.h).floor() as i32) }
    fn nearest(&self, p: V) -> [f32; 3] {
        let c = self.cell(p);
        // rings of cells around the query's: ring r holds nothing nearer than (r - 1) cells; beyond `last` there are no cells
        let (a, b) = (self.cell(self.lo), self.cell(self.hi));
        let last = (0..3).map(|k| (c[k] - a[k]).abs().max((c[k] - b[k]).abs())).max().unwrap();
        let (mut best, mut bn) = (f64::MAX, [0.0f32; 3]);
        for r in 0..=last {
            for dx in -r..=r { for dy in -r..=r { for dz in -r..=r {
                if dx.abs().max(dy.abs()).max(dz.abs()) != r { continue; }
                if let Some(l) = self.cells.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) {
                    for &i in l { let (q, n) = &self.pts[i as usize]; let d = dot(sub(*q, p), sub(*q, p)); if d < best { best = d; bn = *n; } }
                }
            } } }
            if best.sqrt() <= r as f64 * self.h { break; }
        }
        bn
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
