//! Constant-radius fillets and equal-distance chamfers on edges of B-rep bodies.
//!
//! Every blended edge between faces F1, F2 is replaced by two contact curves (one on each face, parallel to the
//! edge) and a blend face between them: fillet = cylinder (plane/plane) or torus (plane/cylinder); chamfer = plane
//! or cone (see `edge.rs` for the rolling-ball rule). The body is rebuilt face by face; a face's loop keeps its
//! edges, with each blended edge replaced by its contact curve, and each end is resolved at the vertex.
//!
//! Vertex rules (vertices of valence 3 only; k = number of blended edge ends at the vertex):
//! - k = 1: the blend ends on the third face F3 (a plane) in the curve blend ∩ F3 (ellipse, or line for a chamfer);
//!   the two other edges of the vertex are cut where the contact curves cross them, F3 gains the end curve.
//! - k = 2: the two blends meet along a miter curve: for fillets the cylinders (equal radii, axes meeting at O)
//!   intersect in the ellipse in the plane through O normal to `a1 - a2` (a_i = spine direction leaving the
//!   vertex; two ends of one blend, or collinear ends, give the plane normal to the spine and a plain section);
//!   for chamfers the line where the two planes meet. The unblended third edge is cut at the single point where
//!   both contact curves reach it (required to be the same point: true for right-angle corners, else Unsupported);
//!   the two contact curves on the shared face are cut where they cross.
//! - k = 3: fillets meet in a sphere patch (centre where the three balls coincide, radius r) bounded by the three
//!   section arcs; chamfers meet in the single point where the three chamfer planes cross (no corner face).
//!
//! Anything else (other surface pairs, vertices of other valence, corners whose contact points disagree) returns
//! `BlendError::Unsupported`; a size that makes edges or faces collide returns `TooLarge` with the largest size
//! that works.
mod build;
mod curves;
mod edge;

use crate::geom::*;
use crate::nurbs::{ConicC, Crv, LineC};
use crate::topo::*;
use curves::{meet, t_near, CylSec};
use edge::{out_normal, Blend, Geo, Op};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub const OP_FILLET: u32 = 2;
pub const OP_CHAMFER: u32 = 3;

#[derive(Debug, Clone, PartialEq)]
pub enum BlendError {
    /// size not positive and finite, or an edge that is not in the body
    BadInput(String),
    /// the edge is not shared by exactly two different faces
    NotTwoFaces(Id<Edge>),
    /// the two faces meet smoothly: nothing to blend
    Tangent(Id<Edge>),
    Unsupported(String),
    /// the size is too large for the adjacent faces; `max` is the largest size that works
    TooLarge { max: f64 },
}
impl std::fmt::Display for BlendError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            BlendError::BadInput(m) => write!(f, "blend: {m}"),
            BlendError::NotTwoFaces(e) => write!(f, "blend: edge {e:?} is not between two faces"),
            BlendError::Tangent(e) => write!(f, "blend: edge {e:?} is tangent (smooth), nothing to blend"),
            BlendError::Unsupported(m) => write!(f, "blend: unsupported: {m}"),
            BlendError::TooLarge { max } => write!(f, "blend: size too large for the adjacent faces (largest: {max})"),
        }
    }
}
impl std::error::Error for BlendError {}

/// internal failure: a hard error, or a geometric collision that a smaller size may avoid
pub(crate) enum Fail { Hard(BlendError), Size(#[allow(dead_code)] String) }
impl From<BlendError> for Fail { fn from(e: BlendError) -> Fail { Fail::Hard(e) } }
pub(crate) fn unsup<T>(m: impl Into<String>) -> Result<T, Fail> { Err(Fail::Hard(BlendError::Unsupported(m.into()))) }
pub(crate) fn size<T>(m: impl Into<String>) -> Result<T, Fail> {
    let m = m.into();
    if crate::debug("blend") { eprintln!("blend: size failure: {m}"); }
    Err(Fail::Size(m))
}
type R<T> = Result<T, Fail>;

/// the point x with n_i . x = d_i for three independent normals
fn solve3(n: [V; 3], d: [f64; 3]) -> Option<V> {
    let det = dot(n[0], cross(n[1], n[2]));
    if det.abs() < 1e-9 { return None; }
    Some(mulv(addv(addv(mulv(cross(n[1], n[2]), d[0]), mulv(cross(n[2], n[0]), d[1])), mulv(cross(n[0], n[1]), d[2])), 1.0 / det))
}

/// Fillet the edges with a rolling ball of radius `r`. The input body is untouched; the new faces and edges carry
/// `Origin { op: OP_FILLET, src: edge id + 1 }` (a corner patch carries the smallest of its edges).
pub fn fillet(b: &Body, edges: &[Id<Edge>], r: f64) -> Result<Body, BlendError> { run(b, edges, Op::Fillet(r)) }
/// Chamfer the edges by the distance `d` along both faces (`OP_CHAMFER` provenance as for `fillet`).
pub fn chamfer(b: &Body, edges: &[Id<Edge>], d: f64) -> Result<Body, BlendError> { run(b, edges, Op::Chamfer(d)) }

fn run(b: &Body, edges: &[Id<Edge>], op: Op) -> Result<Body, BlendError> {
    let s = op.size();
    if !(s > 0.0 && s.is_finite()) { return Err(BlendError::BadInput("size must be positive and finite".into())); }
    if let Some(e) = edges.iter().find(|e| e.ix() >= b.edges.len()) { return Err(BlendError::BadInput(format!("edge {e:?} is not in the body"))); }
    match build(b, edges, op) {
        Ok(r) => Ok(r),
        Err(Fail::Hard(e)) => Err(e),
        Err(Fail::Size(_)) => {
            let with = |x: f64| match op { Op::Fillet(_) => Op::Fillet(x), Op::Chamfer(_) => Op::Chamfer(x) };
            let (mut lo, mut hi) = (0.0, s);
            for _ in 0..44 { let m = 0.5 * (lo + hi); if build(b, edges, with(m)).is_ok() { lo = m } else { hi = m } }
            Err(BlendError::TooLarge { max: lo })
        }
    }
}

type Uses = HashMap<Id<Edge>, Vec<(Id<Face>, bool)>>;
fn build(b: &Body, edges: &[Id<Edge>], op: Op) -> R<Body> {
    let mut ids = edges.to_vec();
    ids.sort_by_key(|e| e.0);
    ids.dedup();
    let mut uses: Uses = HashMap::new();
    for f in b.shell_faces() { for ce in b.face_coedges(f) { uses.entry(ce.edge).or_default().push((f, ce.sense)); } }
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for (_, v) in b.vertices.iter() { for k in 0..3 { lo[k] = lo[k].min(v.p[k]); hi[k] = hi[k].max(v.p[k]); } }
    let scale = norm(sub(hi, lo)).max(1e-9);
    let bls = ids.iter().map(|&e| Blend::new(b, e, uses.get(&e).map_or(&[][..], |v| &v[..]), op, scale)).collect::<R<Vec<_>>>()?;
    let touched = bls.iter().flat_map(|bl| b.edges.get(bl.e).v).collect();
    Ctx { b, op, scale, tol: b.tol.max(1e-9), touched, idx: ids.iter().enumerate().map(|(i, &e)| (e, i)).collect(), bls, nb: Body { tol: b.tol, ..Default::default() },
          vmap: HashMap::new(), emap: HashMap::new(), vk: HashMap::new(), cap: HashMap::new(), fcap: HashMap::new(), capc: HashMap::new(), contact: HashMap::new(), patches: vec![] }.rebuild()
}

/// a vertex shared by curves meeting there: a blended edge's contact curve at one end on one face, or an unblended
/// edge's trimmed end
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key { C(Id<Edge>, u8, Id<Face>), G(Id<Edge>, u8) }

/// a face corner at vertex `v`: coedge `a` ends there, coedge `b` starts there
struct Jn { f: Id<Face>, a: (Id<Edge>, bool), b: (Id<Edge>, bool) }

struct Ctx<'a> {
    b: &'a Body,
    op: Op,
    scale: f64,
    tol: f64,
    bls: Vec<Blend>,
    touched: HashSet<Id<Vertex>>,
    idx: HashMap<Id<Edge>, usize>,
    nb: Body,
    vmap: HashMap<Id<Vertex>, Id<Vertex>>,
    emap: HashMap<Id<Edge>, Id<Edge>>,
    vk: HashMap<Key, Id<Vertex>>,
    /// per (blend, end): the edges from the contact point on f[0] to the contact point on f[1]
    cap: HashMap<(usize, usize), Vec<Id<Edge>>>,
    /// the end curve of a blend that stops on a face (k = 1), by vertex
    fcap: HashMap<Id<Vertex>, Id<Edge>>,
    /// end curves by their two vertices
    capc: HashMap<(u32, u32), Id<Edge>>,
    contact: HashMap<(Id<Edge>, Id<Face>), Id<Edge>>,
    /// sphere patches: the three blend ends that meet
    patches: Vec<(V, Vec<(usize, usize)>)>,
}

impl<'a> Ctx<'a> {
    fn pos(&self, v: Id<Vertex>) -> V { self.nb.vertices.get(v).p }
    fn vert(&mut self, p: V) -> Id<Vertex> { self.nb.vertices.push(Vertex { p, tol: self.tol }) }
    fn old_vertex(&mut self, v: Id<Vertex>) -> Id<Vertex> {
        if let Some(&x) = self.vmap.get(&v) { return x; }
        let x = self.nb.vertices.push(self.b.vertices.get(v).clone());
        self.vmap.insert(v, x);
        x
    }
    /// one vertex at `p` for all the keys; a key that already has a vertex must agree on the position
    fn link(&mut self, keys: &[Key], p: V) -> R<()> {
        let have = keys.iter().find_map(|k| self.vk.get(k).copied());
        let id = match have {
            Some(v) => { if norm(sub(self.pos(v), p)) > 1e-7 * self.scale { return unsup("the blends reach a shared edge at different points (corner needs a setback)"); } v }
            None => self.vert(p),
        };
        for &k in keys { self.vk.entry(k).or_insert(id); }
        Ok(())
    }
    /// keys of a blended edge's end on a face (both ends of a closed edge share the vertex)
    fn ckeys(&self, i: usize, end: usize, f: Id<Face>) -> Vec<Key> {
        let e = self.bls[i].e;
        if self.bls[i].closed { vec![Key::C(e, 0, f), Key::C(e, 1, f)] } else { vec![Key::C(e, end as u8, f)] }
    }
    fn cv(&self, i: usize, end: usize, f: Id<Face>) -> R<Id<Vertex>> {
        match self.vk.get(&Key::C(self.bls[i].e, end as u8, f)) { Some(&v) => Ok(v), None => unsup("a blend end whose contact point on a face was not found") }
    }
    fn pv(&self, v: Id<Vertex>) -> V { self.b.vertices.get(v).p }

    /// crossing of the contact curves of blends i and k on the face (or, when they are the same ball there, the
    /// contact point of the pass-through)
    fn tt(&self, i: usize, k: usize, f: Id<Face>, p: V) -> R<V> {
        let (bi, bk) = (&self.bls[i], &self.bls[k]);
        let (si, sk) = (bi.side(f), bk.side(f));
        let (qi, qk) = (bi.ball(self.b, p).q[si], bk.ball(self.b, p).q[sk]);
        if norm(sub(qi, qk)) < 1e-9 * self.scale { return Ok(qi); }
        match meet(bi.contact[si].as_ref(), bk.contact[sk].as_ref(), p) { Some(q) => Ok(q), None => unsup("two contact curves on a face do not cross") }
    }
    /// where blend i's contact curve on `f` reaches the unblended edge g
    fn hit(&self, i: usize, f: Id<Face>, g: Id<Edge>, p: V) -> R<V> {
        let Some(c) = self.b.edges.get(g).curve.as_ref() else { return unsup("an edge without a curve") };
        match meet(self.bls[i].contact[self.bls[i].side(f)].as_ref(), c.as_ref(), p) { Some(q) => Ok(q), None => size("a contact curve does not reach the neighbouring edge") }
    }

    fn rebuild(mut self) -> R<Body> {
        // face corners at vertices of blended edges
        let mut jn: HashMap<Id<Vertex>, Vec<Jn>> = HashMap::new();
        for f in self.b.shell_faces() {
            for l in &self.b.faces.get(f).loops {
                let co = &self.b.loops.get(*l).coedges;
                for i in 0..co.len() {
                    let (a, bb) = (self.b.coedges.get(co[i]), self.b.coedges.get(co[(i + 1) % co.len()]));
                    let v = self.b.coedge_ends(co[i]).1;
                    if self.touched.contains(&v) { jn.entry(v).or_default().push(Jn { f, a: (a.edge, a.sense), b: (bb.edge, bb.sense) }); }
                }
            }
        }
        let mut vs: Vec<Id<Vertex>> = jn.keys().copied().collect();
        vs.sort_by_key(|v| v.0);
        for v in vs { self.corner(v, &jn[&v])?; }
        // contact curves, faces
        for i in 0..self.bls.len() { for s in 0..2 { self.contact_edge(i, s)?; } }
        let mut shell_of: HashMap<Id<Face>, usize> = HashMap::new();
        let mut shells: Vec<Vec<Id<Face>>> = vec![];
        let mut fmap: HashMap<Id<Face>, Id<Face>> = HashMap::new();
        for (si, sh) in self.b.shells.iter() {
            let mut fs = vec![];
            for &f in &sh.faces { shell_of.insert(f, si.ix()); let nf = self.old_face(f)?; fmap.insert(f, nf); fs.push(nf); }
            shells.push(fs);
        }
        let mut used: HashMap<Id<Edge>, bool> = HashMap::new();
        for i in 0..self.bls.len() { let f = self.blend_face(i, &mut used)?; shells[shell_of[&self.bls[i].f[0]]].push(f); }
        for (o, p) in std::mem::take(&mut self.patches) { let f = self.patch_face(o, &p, &used)?; shells[shell_of[&self.bls[p[0].0].f[0]]].push(f); }
        // the faces that changed must not overlap themselves (a size that is too large makes contact curves cross)
        let mut changed: Vec<Id<Face>> = (self.b.faces.len()..self.nb.faces.len()).map(Id::new).collect();
        changed.extend(self.bls.iter().flat_map(|bl| bl.f).chain(jn.values().flatten().map(|j| j.f)).map(|f| fmap[&f]));
        changed.sort_by_key(|f| f.0);
        changed.dedup();
        self.validate(&changed)?;
        for ((_, sh), faces) in self.b.shells.iter().zip(shells) { self.nb.shells.push(Shell { faces, closed: sh.closed }); }
        // safety net: a corner rule applied outside its conditions must never return a wrong body
        let r = crate::check::check(&self.nb, 5, 1);
        if r.violations() > 0 { return unsup(format!("the result failed the body check ({r:?}); the corner or surface case is outside the supported set")); }
        Ok(self.nb)
    }

    /// the two blend ends are one ball section (the same ball centre and contact points, in either order of faces)
    fn same_ball(&self, i: usize, k: usize, p: V) -> bool {
        let (a, c) = (self.bls[i].ball(self.b, p), self.bls[k].ball(self.b, p));
        let near = |x: V, y: V| norm(sub(x, y)) < 1e-9 * self.scale;
        near(a.o, c.o) && ((near(a.q[0], c.q[0]) && near(a.q[1], c.q[1])) || (near(a.q[0], c.q[1]) && near(a.q[1], c.q[0])))
    }

    /// vertices, cut edges and end curves at one vertex of blended edges
    fn corner(&mut self, v: Id<Vertex>, js: &[Jn]) -> R<()> {
        if js.len() != 3 { return unsup(format!("a blended edge at a vertex of valence {}", js.len())); }
        let p = self.pv(v);
        for j in js {
            let (ia, ib) = (self.idx.get(&j.a.0).copied(), self.idx.get(&j.b.0).copied());
            let (ea, eb) = (j.a.1 as usize, !j.b.1 as usize);
            match (ia, ib) {
                (Some(i), Some(k)) => { let q = self.tt(i, k, j.f, p)?; let keys = [self.ckeys(i, ea, j.f), self.ckeys(k, eb, j.f)].concat(); self.link(&keys, q)?; }
                (Some(i), None) => { let q = self.hit(i, j.f, j.b.0, p)?; let keys = [self.ckeys(i, ea, j.f), vec![Key::G(j.b.0, eb as u8)]].concat(); self.link(&keys, q)?; }
                (None, Some(k)) => { let q = self.hit(k, j.f, j.a.0, p)?; let keys = [self.ckeys(k, eb, j.f), vec![Key::G(j.a.0, ea as u8)]].concat(); self.link(&keys, q)?; }
                (None, None) => {}
            }
        }
        let ends: Vec<(usize, usize)> = (0..self.bls.len()).flat_map(|i| (0..2).map(move |e| (i, e))).filter(|&(i, e)| self.b.edges.get(self.bls[i].e).v[e] == v).collect();
        if ends.iter().any(|&(i, _)| self.bls[i].sg != self.bls[ends[0].0].sg) { return unsup("a corner of convex and concave blended edges"); }
        match (self.op, ends.len()) {
            (_, 1) => {
                let (i, e) = ends[0];
                let Some(j3) = js.iter().find(|j| !self.idx.contains_key(&j.a.0) && !self.idx.contains_key(&j.b.0)) else { return unsup("a blended end whose vertex has no face between its unblended edges") };
                let cap = match self.op {
                    Op::Fillet(_) => {
                        let Some(Analytic::Plane { o, n }) = self.b.faces.get(j3.f).surface.analytic() else { return unsup("a fillet that ends on a face that is not a plane") };
                        self.cyl_cap(i, e, o, n)?
                    }
                    Op::Chamfer(_) => {
                        if matches!(self.bls[i].geo, Geo::Circle { .. }) { return unsup("a cone chamfer of a circular edge that ends on a face"); }
                        self.seg_cap(i, e)?
                    }
                };
                self.cap.insert((i, e), vec![cap]);
                self.fcap.insert(v, cap);
            }
            (Op::Fillet(_), 2) => {
                let (a, c) = (ends[0], ends[1]);
                let (ba, bc) = (self.bls[a.0].ball(self.b, p), self.bls[c.0].ball(self.b, p));
                let same = self.same_ball(a.0, c.0, p);
                let cap = match (self.bls[a.0].geo, self.bls[c.0].geo) {
                    (Geo::Circle { .. }, _) | (_, Geo::Circle { .. }) => {
                        if !same { return unsup("two different torus blends meeting at a vertex"); }
                        self.meridian_cap(a.0, a.1, ba.o)?
                    }
                    (Geo::Line { d: da }, Geo::Line { d: dc }) => {
                        let away = |d: V, e: usize| if e == 0 { d } else { mulv(d, -1.0) };
                        let (xa, xc) = (away(da, a.1), away(dc, c.1));
                        let (o, n) = if same { (ba.o, da) } else {
                            // spine lines (ba.o + s da) and (bc.o + t dc) must meet
                            let (w, k) = (sub(bc.o, ba.o), dot(da, dc));
                            let den = 1.0 - k * k;
                            if den < 1e-12 { return unsup("two fillets whose axes are parallel but not the same line"); }
                            let (s, t) = ((dot(w, da) - k * dot(w, dc)) / den, (k * dot(w, da) - dot(w, dc)) / den);
                            let (pa, pc) = (addv(ba.o, mulv(da, s)), addv(bc.o, mulv(dc, t)));
                            if norm(sub(pa, pc)) > 1e-9 * self.scale { return unsup("two fillet axes that do not meet"); }
                            (pa, sub(xa, xc))
                        };
                        self.cyl_cap(a.0, a.1, o, n)?
                    }
                };
                for e in [a, c] { self.cap.insert(e, vec![cap]); }
            }
            (Op::Chamfer(_), 2) => {
                if ends.iter().any(|&(i, _)| matches!(self.bls[i].geo, Geo::Circle { .. })) && !self.same_ball(ends[0].0, ends[1].0, p) { return unsup("two different cone chamfers meeting at a vertex"); }
                let cap = self.seg_cap(ends[0].0, ends[0].1)?; for e in [ends[0], ends[1]] { self.cap.insert(e, vec![cap]); } }
            (Op::Fillet(_), 3) => {
                // the common ball centre: at distance r inside all three faces
                let mut fs: Vec<Id<Face>> = ends.iter().flat_map(|&(i, _)| self.bls[i].f).collect();
                fs.sort_by_key(|f| f.0);
                fs.dedup();
                if fs.len() != 3 { return unsup("three fillets at a vertex that do not bound three faces"); }
                let ns: Vec<V> = fs.iter().map(|&f| out_normal(self.b, f, p)).collect();
                let Some(x) = solve3([ns[0], ns[1], ns[2]], [-self.bls[ends[0].0].sg * self.op.size(); 3]) else { return unsup("three fillets whose face normals are dependent") };
                let o = addv(p, x);
                for &(i, e) in &ends {
                    let Some(t) = self.bls[i].tube else { return unsup("a vertex blend of torus fillets") };
                    if norm(cross(sub(o, self.bls[i].ball(self.b, p).o), t.z)) > 1e-9 * self.scale { return unsup("three fillets at a vertex whose balls do not coincide"); }
                    let cap = self.cyl_cap(i, e, o, t.z)?;
                    self.cap.insert((i, e), vec![cap]);
                }
                self.patches.push((o, ends));
            }
            (Op::Chamfer(_), 3) => {
                if ends.iter().any(|&(i, _)| matches!(self.bls[i].geo, Geo::Circle { .. })) { return unsup("a vertex of three chamfers on circular edges"); }
                // the three chamfer planes meet in one point
                let pl: Vec<(V, V)> = ends.iter().map(|&(i, _)| { let bl = self.bls[i].ball(self.b, p); let d = self.bls[i].geo.tangent(p); (bl.q[0], unit(cross(sub(bl.q[1], bl.q[0]), d))) }).collect();
                let Some(x) = solve3([pl[0].1, pl[1].1, pl[2].1], [dot(pl[0].1, pl[0].0), dot(pl[1].1, pl[1].0), dot(pl[2].1, pl[2].0)]) else { return unsup("three chamfer planes that do not meet in a point") };
                let apex = self.vert(x);
                for &(i, e) in &ends {
                    let f = self.bls[i].f;
                    let (c0, c1) = (self.cv(i, e, f[0])?, self.cv(i, e, f[1])?);
                    let (s0, s1) = (self.segment(i, c0, apex), self.segment(i, apex, c1));
                    self.cap.insert((i, e), vec![s0, s1]);
                }
            }
            (_, k) => return unsup(format!("{k} blended edges at a vertex")),
        }
        Ok(())
    }

}
