//! Point containment for a closed face set: the sign of (q - p) · n at the closest boundary point p, where n is
//! the face normal for a face-interior p and the sum of the adjacent face normals for an edge point (pseudonormal).
//! Faces and edges carry boxes: a point outside the solid's box is outside, and candidates whose box is farther
//! than the best distance so far are skipped, so a query costs the few features near the point.
use crate::geom::*;
use crate::topo::*;
use crate::trim::Trim;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side { In, Out, On }

type Box3 = [f64; 6];
/// distance from q to the box (0 inside)
fn box_dist(b: &Box3, q: V) -> f64 { (0..3).map(|k| { let d = (b[2 * k] - q[k]).max(q[k] - b[2 * k + 1]).max(0.0); d * d }).sum::<f64>().sqrt() }

pub struct Solid<'a> {
    b: &'a Body,
    /// face, its trim (topology sampling) and box
    faces: Vec<(Id<Face>, &'a Trim, Box3)>,
    /// edge polyline, box and the faces using the edge
    edges: Vec<(Vec<V>, Box3, Vec<Id<Face>>)>,
    bb: Box3,
}

impl<'a> Solid<'a> {
    /// the closed face set `faces` with their trims and boxes (`trims[i]`, `boxes[i]` belong to `faces[i]`); edge
    /// polylines are the trims' own
    pub fn new(b: &'a Body, faces: &[Id<Face>], trims: &'a [Trim], boxes: &[Box3]) -> Self {
        let mut at: HashMap<Id<Edge>, usize> = HashMap::new();
        let mut edges: Vec<(Vec<V>, Box3, Vec<Id<Face>>)> = vec![];
        for (k, &f) in faces.iter().enumerate() {
            for it in trims[k].loops.iter().flatten() {
                let i = *at.entry(it.e).or_insert_with(|| {
                    let mut bb = [f64::MAX, f64::MIN, f64::MAX, f64::MIN, f64::MAX, f64::MIN];
                    for p in &it.p { for a in 0..3 { bb[2 * a] = bb[2 * a].min(p[a]); bb[2 * a + 1] = bb[2 * a + 1].max(p[a]); } }
                    edges.push((it.p.clone(), bb, vec![]));
                    edges.len() - 1
                });
                edges[i].2.push(f);
            }
        }
        let mut bb = [f64::MAX, f64::MIN, f64::MAX, f64::MIN, f64::MAX, f64::MIN];
        for x in boxes { for a in 0..3 { bb[2 * a] = bb[2 * a].min(x[2 * a]); bb[2 * a + 1] = bb[2 * a + 1].max(x[2 * a + 1]); } }
        Solid { b, faces: faces.iter().zip(trims).zip(boxes).map(|((&f, t), &x)| (f, t, x)).collect(), edges, bb }
    }
    /// whether the box overlaps the solid's box (a face whose box does not is outside the solid)
    pub fn near(&self, b: &[f64; 6]) -> bool { (0..3).all(|k| b[2 * k] <= self.bb[2 * k + 1] && self.bb[2 * k] <= b[2 * k + 1]) }
    fn normal(&self, f: Id<Face>, p: V) -> V {
        let fc = self.b.faces.get(f);
        let uv = fc.surface.uv_of(p);
        let d = fc.surface.ev(uv[0], uv[1]);
        let n = unit(cross(d.u, d.v));
        if fc.sense { n } else { mulv(n, -1.0) }
    }
    /// side of q; `On` within `tol` of the boundary
    pub fn side(&self, q: V, tol: f64) -> Side {
        if box_dist(&self.bb, q) > tol { return Side::Out; }
        // (distance, outside?)
        let mut best = (f64::MAX, false);
        for (f, t, bx) in &self.faces {
            if box_dist(bx, q) >= best.0 { continue; }
            let s = self.b.faces.get(*f).surface.as_ref();
            let p = { let uv = s.uv_of(q); s.ev(uv[0], uv[1]).p };
            let d = norm(sub(q, p));
            if d < best.0 && t.inside(t.uv(s, p)) { best = (d, dot(sub(q, p), self.normal(*f, p)) >= 0.0); }
        }
        for (pl, bx, fs) in &self.edges {
            if box_dist(bx, q) >= best.0 { continue; }
            for w in pl.windows(2) {
                let ab = sub(w[1], w[0]);
                let u = (dot(sub(q, w[0]), ab) / dot(ab, ab).max(1e-300)).clamp(0.0, 1.0);
                let p = addv(w[0], mulv(ab, u));
                let d = norm(sub(q, p));
                if d < best.0 {
                    let n = fs.iter().fold([0.0; 3], |a, &f| addv(a, self.normal(f, p)));
                    best = (d, dot(sub(q, p), n) >= 0.0);
                }
            }
        }
        if best.0 <= tol { Side::On } else if best.1 { Side::Out } else { Side::In }
    }
}
